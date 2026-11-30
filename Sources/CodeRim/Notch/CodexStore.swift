import Foundation
import CSQLite
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

enum CodexStore {
    static var stateURL: URL {
        CodexProfile.default().stateURL
    }

    /// Optional desktop titles supplement the local rollout catalogue.
    static var desktopStoreURL: URL {
        CodexProfile.default().desktopStoreURL
    }

    struct Thread: Sendable {
        let id: String
        let rollout: URL
        let cwd: String
        let title: String?
        let savedProjectName: String?
        let agentName: String?
        let parentThread: AgentSession.ParentThread?
        var model: String? = nil
        var effort: String? = nil
        var daybreak = false
        var indexedTokens: Int64? = nil
        var createdAt: Date? = nil
        var updatedAt: Date? = nil

        var displayTitle: String { title ?? agentName ?? "Task \(id.prefix(8))" }
        var projectName: String {
            if let savedProjectName { return savedProjectName }
            if Self.isProjectlessWorkspace(cwd) { return "" }
            let folder = URL(fileURLWithPath: cwd).lastPathComponent
            return Self.isGeneric(folder) ? displayTitle : folder
        }

        /// Desktop projectless tasks use Documents/Codex/YYYY-MM-DD/task-folder.
        /// Match that structure, never arbitrary short project names like "unf".
        static func isProjectlessWorkspace(_ cwd: String) -> Bool {
            let parts = cwd.replacingOccurrences(of: "\\", with: "/").split(separator: "/")
            guard parts.count >= 4 else { return false }
            let suffix = Array(parts.suffix(4))
            return suffix[0].lowercased() == "documents" && suffix[1].lowercased() == "codex"
                && suffix[2].range(of: #"^\d{4}-\d{2}-\d{2}$"#, options: .regularExpression) != nil
        }

        static func isGeneric(_ name: String) -> Bool {
            ["", "/", "codex", ".codex", "unknown project"].contains(name.lowercased())
        }
    }

    /// Retained values of the initial query; later statements may observe a newer WAL state.
    private struct CatalogRow {
        let id, rollout, cwd, prompt, project: String
        let name, nickname, source, model, effort: String?
        let tokens: Int64?
        let created, updated: Date?
        let daybreak: Bool

        #if CODERIM_RUST_ACCOUNTING
        init(_ row: CRLocalThreadRow) {
            func title(_ name: CRLocalThreadName) -> String? {
                guard let bytes = name.bytes else { return nil }
                let value = String(decoding: UnsafeBufferPointer(start: bytes, count: name.length), as: UTF8.self)
                return name.ready != 0 ? value : CodexStore.cleanTitle(value)
            }
            func optional(_ text: UnsafePointer<CChar>?) -> String? {
                guard let text, text.pointee != 0 else { return nil }
                return String(cString: text)
            }
            func date(_ milliseconds: Int64) -> Date? {
                milliseconds > 0 ? Date(timeIntervalSince1970: TimeInterval(milliseconds) / 1_000) : nil
            }
            id = String(cString: row.id)
            rollout = String(cString: row.rollout)
            cwd = String(cString: row.cwd)
            prompt = String(cString: row.prompt)
            project = String(cString: row.project)
            name = title(row.name)
            nickname = title(row.nickname)
            source = optional(row.source)
            model = optional(row.model)
            effort = optional(row.effort)
            tokens = row.tokens > 0 ? row.tokens : nil
            created = date(row.created)
            updated = date(row.updated)
            daybreak = row.daybreak || optional(row.daybreak_fallback)?.lowercased() == "true"
        }
        #else
        init(_ row: [String]) {
            id = row[0]
            rollout = row[1]
            cwd = row[2]
            name = CodexStore.cleanTitle(row[3])
            prompt = row[4]
            project = row[5]
            source = row[6]
            nickname = CodexStore.cleanTitle(row[7])
            model = row[8].isEmpty ? nil : row[8]
            effort = row[9].isEmpty ? nil : row[9]
            daybreak = row[10] == "1" || row[10].lowercased() == "true"
            tokens = Int64(row[11]).flatMap { (1...1_000_000_000_000).contains($0) ? $0 : nil }
            created = CodexStore.timestamp(milliseconds: row[12])
            updated = CodexStore.timestamp(milliseconds: row[13])
        }
        #endif
    }

    static func threads(in url: URL, desktopStore: URL? = nil,
                        limit: Int? = nil, includeArchived: Bool = false) -> [Thread] {
        guard let db = SQLiteStore.open(url) else { return [] }
        defer { sqlite3_close(db) }
        #if CODERIM_RUST_ACCOUNTING
        var rows: [CatalogRow] = []
        let fields = withUnsafeMutablePointer(to: &rows) { output in
            cr_read_local_thread_rows(UnsafeMutableRawPointer(db), includeArchived, limit != nil,
                                      Int64(limit ?? 0), output) { context, raw in
                guard let context, let raw else { return }
                context.assumingMemoryBound(to: [CatalogRow].self).pointee.append(CatalogRow(raw.pointee))
            }
        }
        guard fields & UInt8(CR_THREAD_ROLLOUT) != 0 else { return [] }
        #else
        let columns = Set(SQLiteStore.rows(in: db, sql: "PRAGMA table_info(threads)", columns: 6).map { $0[1] })
        guard columns.contains("rollout_path") else { return [] }
        let name = columns.contains("name") ? "substr(name, 1, 161)" : "NULL"
        func timestampColumn(_ seconds: String) -> String {
            let milliseconds = seconds + "_ms"
            if columns.contains(milliseconds) && columns.contains(seconds) {
                return "COALESCE(\(milliseconds), \(seconds) * 1000)"
            }
            if columns.contains(milliseconds) { return milliseconds }
            return columns.contains(seconds) ? "\(seconds) * 1000" : "NULL"
        }
        let updated = timestampColumn("updated_at")
        let created = timestampColumn("created_at")
        let tokens = columns.contains("tokens_used") ? "tokens_used" : "NULL"
        let project = columns.contains("project_id") ? "project_id" : "NULL"
        let source = columns.contains("source") ? "substr(source, 1, 8193)" : "NULL"
        let nickname = columns.contains("agent_nickname") ? "substr(agent_nickname, 1, 161)" : "NULL"
        let model = columns.contains("model") ? "substr(model, 1, 81)" : "NULL"
        let effort = columns.contains("reasoning_effort") ? "substr(reasoning_effort, 1, 33)" : "NULL"
        let daybreak = columns.contains("daybreak_enabled") ? "daybreak_enabled" : "NULL"
        let archiveFilter = includeArchived ? "" : "WHERE archived = 0"
        let bound = limit.map { " LIMIT \(max(1, $0))" } ?? ""
        let rows = SQLiteStore.rows(
            in: db,
            sql: "SELECT id, rollout_path, cwd, \(name), substr(title, 1, 161), \(project), \(source), \(nickname), \(model), \(effort), \(daybreak), \(tokens), \(created), \(updated) FROM threads \(archiveFilter) ORDER BY \(updated) DESC\(bound)",
            columns: 14
        ).map(CatalogRow.init)
        #endif
        #if CODERIM_RUST_ACCOUNTING
        let projects = labels(in: db, desktop: false)
        #else
        let projectRows = SQLiteStore.rows(in: db, sql: "SELECT id, name FROM projects", columns: 2)
        let projects = Dictionary(projectRows.compactMap { row in
            cleanTitle(row[1]).map { (row[0], $0) }
        }, uniquingKeysWith: { first, _ in first })
        #endif
        let desktopTitles = desktopStore.map(titles(in:)) ?? [:]
        let spawns = rows.map { row in row.source.flatMap { spawn(in: $0, excluding: row.id) } }
        let agentNames = rows.indices.map { rows[$0].nickname ?? spawns[$0]?.nickname }
        let titles = rows.indices.map { index in
            let row = rows[index]
            return title(name: row.name, desktopTitle: desktopTitles[row.id], prompt: row.prompt,
                         rollout: row.rollout, isAgent: agentNames[index] != nil || spawns[index] != nil)
        }
        // Resolve the main chat even when an intermediate agent has finished,
        // been archived, or fallen outside the live catalogue's limit.
        var parentIDs = Dictionary(rows.indices.compactMap { index in
            spawns[index].map { (rows[index].id, $0.parentID) }
        }, uniquingKeysWith: { first, _ in first })
        var resolvedTitles: [String: String] = [:]
        if !parentIDs.isEmpty {
            resolvedTitles = Dictionary(rows.indices.map { index in
                (rows[index].id, titles[index] ?? agentNames[index] ?? "Task \(rows[index].id.prefix(8))")
            }, uniquingKeysWith: { first, _ in first })
        }
        var known = parentIDs.isEmpty ? Set<String>() : Set(rows.map { $0.id })
        var frontier = Set(parentIDs.values).subtracting(known)
        for _ in 0..<64 {
            guard !frontier.isEmpty else { break }
            let missing = frontier.sorted()
            known.formUnion(frontier)
            frontier.removeAll(keepingCapacity: true)
            var updatedIDs: Set<String> = []
            func applyParent(_ id: String, _ name: String, _ prompt: String, _ rawNickname: String,
                             _ source: String, _ rollout: String) {
                let nickname = cleanTitle(rawNickname)
                let spawn = spawn(in: source, excluding: id)
                let isAgent = nickname != nil || spawn != nil
                resolvedTitles[id] = title(name: cleanTitle(name), desktopTitle: desktopTitles[id],
                    prompt: prompt, rollout: rollout, isAgent: isAgent)
                    ?? nickname ?? "Task \(id.prefix(8))"
                parentIDs[id] = spawn?.parentID
                updatedIDs.insert(id)
            }
            #if CODERIM_RUST_ACCOUNTING
            readAncestors(db, fields: fields, missing: missing, visit: applyParent)
            #else
            for start in stride(from: 0, to: missing.count, by: 128) {
                let ids = Array(missing[start..<min(start + 128, missing.count)])
                let placeholders = Array(repeating: "?", count: ids.count).joined(separator: ",")
                let parents = SQLiteStore.rows(in: db,
                    sql: "SELECT id, \(name), substr(title, 1, 161), \(nickname), \(source), rollout_path FROM threads WHERE id IN (\(placeholders))",
                    columns: 6, bindings: ids)
                for p in parents { applyParent(p[0], p[1], p[2], p[3], p[4], p[5]) }
            }
            #endif
            for id in updatedIDs {
                if let next = parentIDs[id], !known.contains(next) { frontier.insert(next) }
            }
        }
        #if CODERIM_RUST_ACCOUNTING
        let roots = resolvedRoots(parents: parentIDs)
        #endif
        func mainParent(for id: String) -> AgentSession.ParentThread? {
            #if CODERIM_RUST_ACCOUNTING
            if let roots {
                guard let root = roots[id] else { return nil }
                return .init(id: root, title: resolvedTitles[root] ?? desktopTitles[root] ?? "Task \(root.prefix(8))")
            }
            #endif
            guard var current = parentIDs[id] else { return nil }
            var seen: Set<String> = [id]
            while seen.insert(current).inserted {
                guard let next = parentIDs[current] else {
                    return .init(id: current, title: resolvedTitles[current] ?? desktopTitles[current]
                        ?? "Task \(current.prefix(8))")
                }
                current = next
            }
            return nil // A corrupt cycle has no trustworthy main chat.
        }
        return rows.indices.map { index in
            let row = rows[index]
            let parent = mainParent(for: row.id)
            return Thread(id: row.id, rollout: URL(fileURLWithPath: (row.rollout as NSString).expandingTildeInPath),
                   cwd: row.cwd, title: titles[index],
                   savedProjectName: projects[row.project], agentName: agentNames[index], parentThread: parent,
                   model: row.model, effort: row.effort, daybreak: row.daybreak,
                   indexedTokens: row.tokens, createdAt: row.created, updatedAt: row.updated)
        }
    }

    #if CODERIM_RUST_ACCOUNTING
    private typealias ParentVisitor = (String, String, String, String, String, String) -> Void

    private static func readAncestors(_ db: OpaquePointer, fields: UInt8, missing: [String], visit: ParentVisitor) {
        var keys: [UInt8] = []
        keys.reserveCapacity(missing.count * 37)
        for id in missing {
            // The original SQLite bind uses -1, including for an escaped NUL after a UUID.
            keys.append(contentsOf: id.utf8.prefix { $0 != 0 })
            keys.append(0)
        }
        withoutActuallyEscaping(visit) { receiver in
            var receiver = receiver
            withUnsafeMutablePointer(to: &receiver) { context in
                cr_read_local_thread_ancestors(UnsafeMutableRawPointer(db), fields, keys, keys.count, context) { ctx, raw in
                    guard let ctx, let raw else { return }
                    let row = raw.pointee
                    ctx.assumingMemoryBound(to: ParentVisitor.self).pointee(
                        String(cString: row.id), String(cString: row.name), String(cString: row.prompt),
                        String(cString: row.nickname), String(cString: row.source), String(cString: row.rollout))
                }
            }
        }
    }

    private static func resolvedRoots(parents: [String: String]) -> [String: String]? {
        if parents.isEmpty { return [:] }
        let ids = Array(Set(parents.keys).union(parents.values))
        guard let count = Int32(exactly: ids.count) else { return nil }
        let indices = Dictionary(uniqueKeysWithValues: ids.enumerated().map { ($0.element, Int32($0.offset)) })
        let edges = ids.map { parents[$0].flatMap { indices[$0] } ?? -1 }
        var roots = [Int32](repeating: -1, count: ids.count)
        guard cr_catalog_roots(edges, count, &roots) == 1 else { return nil }
        var result: [String: String] = [:]
        result.reserveCapacity(parents.count)
        for i in ids.indices where edges[i] >= 0 && roots[i] >= 0 {
            result[ids[i]] = ids[Int(roots[i])]
        }
        return result
    }
    #endif

    private static func title(name: String?, desktopTitle: String?, prompt: String,
                              rollout: String, isAgent: Bool) -> String? {
        if let explicit = name ?? desktopTitle { return explicit }
        let attachmentPreamble = prompt.hasPrefix("# Files mentioned by the user:")
        if !attachmentPreamble, let label = cleanTitle(prompt) { return label }
        // Only recover the attachment case where Codex saved the generated
        // preamble as its title. Other unavailable titles retain their fallback.
        guard !isAgent, attachmentPreamble else { return nil }
        return CodexChatTitle.read(URL(fileURLWithPath: (rollout as NSString).expandingTildeInPath))
    }

    private static func timestamp(milliseconds raw: String) -> Date? {
        guard let value = Int64(raw), (1...4_102_444_800_000).contains(value) else { return nil }
        return Date(timeIntervalSince1970: TimeInterval(value) / 1_000)
    }

    private struct Spawn {
        let parentID: String
        let nickname: String?
    }

    private static func spawn(in source: String, excluding threadID: String) -> Spawn? {
        guard !source.isEmpty, source.utf8.count <= 8192 else { return nil }
        #if CODERIM_RUST_ACCOUNTING
        var contiguous = source
        let borrowed: (String, String?)? = contiguous.withUTF8 { bytes in
            let fields = cr_local_thread_spawn(bytes.baseAddress, bytes.count)
            guard let parent = fields.parent else { return nil }
            let id = String(decoding: UnsafeBufferPointer(start: parent, count: fields.parent_len), as: UTF8.self)
            let nickname = fields.nickname.map {
                String(decoding: UnsafeBufferPointer(start: $0, count: fields.nickname_len), as: UTF8.self)
            }
            return (id, nickname)
        }
        if let (parent, nickname) = borrowed {
            guard UUID(uuidString: parent) != nil, parent != threadID else { return nil }
            return Spawn(parentID: parent, nickname: nickname.flatMap(cleanTitle))
        }
        #endif
        guard let object = try? JSONSerialization.jsonObject(with: Data(source.utf8)) as? [String: Any],
              let subagent = object["subagent"] as? [String: Any],
              let spawn = subagent["thread_spawn"] as? [String: Any],
              let parentID = spawn["parent_thread_id"] as? String,
              UUID(uuidString: parentID) != nil, parentID != threadID else { return nil }
        return Spawn(parentID: parentID, nickname: (spawn["agent_nickname"] as? String).flatMap(cleanTitle))
    }

    private static func titles(in url: URL) -> [String: String] {
        guard let db = SQLiteStore.open(url) else { return [:] }
        defer { sqlite3_close(db) }
        #if CODERIM_RUST_ACCOUNTING
        return labels(in: db, desktop: true)
        #else
        let rows = SQLiteStore.rows(in: db,
            sql: "SELECT thread_id, display_title FROM local_thread_catalog ORDER BY source_updated_at DESC", columns: 2)
        return Dictionary(rows.compactMap { row in cleanTitle(row[1]).map { (row[0], $0) } },
                          uniquingKeysWith: { first, _ in first })
        #endif
    }

    #if CODERIM_RUST_ACCOUNTING
    private static func labels(in db: OpaquePointer, desktop: Bool) -> [String: String] {
        var labels: [String: String] = [:]
        withUnsafeMutablePointer(to: &labels) { output in
            cr_read_codex_catalog_labels(UnsafeMutableRawPointer(db), desktop ? 1 : 0, output) { context, rawID, bytes, length, ready in
                guard let context, let rawID, let bytes else { return }
                let output = context.assumingMemoryBound(to: [String: String].self)
                let id = String(cString: rawID)
                guard output.pointee[id] == nil else { return }
                let value = String(decoding: UnsafeBufferPointer(start: bytes, count: length), as: UTF8.self)
                output.pointee[id] = ready != 0 ? value : CodexStore.cleanTitle(value)
            }
        }
        return labels
    }
    #endif

    /// Never surface an entire pasted prompt or attachment preamble as a name.
    private static func cleanTitle(_ value: String) -> String? {
        let value = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty, value.count <= 160, !value.contains("\n"),
              !value.contains("\0"), !Thread.isGeneric(value) else { return nil }
        return value
    }
}
