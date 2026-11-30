import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// Resolve display names in memory. The database keeps its existing opaque
/// project/session identities, token events and privacy boundary.
struct CodexAnalyticsNames {
    private let threads: [CodexStore.Thread]
    private let snapshot: AnalyticsSnapshot
    private let sessionMatches: [Int?]
    private let bySession: [String: Int]
    #if CODERIM_RUST_ACCOUNTING
    private let catalog: NativeCatalog?
    #endif

    init(threads: [CodexStore.Thread], snapshot: AnalyticsSnapshot) {
        self.snapshot = snapshot
        self.threads = threads
        #if CODERIM_RUST_ACCOUNTING
        catalog = NativeCatalog(threads: threads)
        if let catalog {
            bySession = [:]
            sessionMatches = snapshot.sessions.map { catalog.match($0.id, detailed: true) }
            return
        }
        #endif
        let matches = Dictionary(threads.indices.map { (UsageStorageIdentity.digest(threads[$0].id), $0) },
                                 uniquingKeysWith: { first, _ in first })
        bySession = matches
        sessionMatches = snapshot.sessions.map { matches[$0.id] }
    }

    private func index(for id: String) -> Int? {
        #if CODERIM_RUST_ACCOUNTING
        if let catalog { return catalog.match(id, detailed: false) }
        #endif
        return bySession[id]
    }

    func applying(projectSessions: [String: Set<String>]) -> AnalyticsSnapshot {
        let sessions = zip(snapshot.sessions, sessionMatches).map { session, index in
            guard let index else { return session }
            let thread = threads[index]
            return SessionUsageSummary(
                id: session.id, projectID: session.projectID,
                projectName: thread.title ?? session.projectName,
                startedAt: session.startedAt, lastActivityAt: session.lastActivityAt,
                usage: session.usage, models: session.models,
                directSubagentCount: session.directSubagentCount,
                imageAttachmentCount: session.imageAttachmentCount, parentSessionID: session.parentSessionID)
        }
        let projects = snapshot.projects.map { project in
            guard CodexStore.Thread.isGeneric(project.name),
                  let members = projectSessions[project.id] else { return project }
            // The Set's traversal selects the first spelling of Swift-equivalent names.
            var names = Set<String>()
            for member in members {
                if let i = index(for: member) { names.insert(threads[i].projectName) }
            }
            guard !names.isEmpty else { return project }
            let sorted = names.sorted()
            let label = sorted.prefix(2).joined(separator: " · ")
                + (sorted.count > 2 ? " (+\(sorted.count - 2))" : "")
            return ProjectUsageSummary(id: project.id, name: label, usage: project.usage,
                                       models: project.models, sessionCount: project.sessionCount)
        }
        return AnalyticsSnapshot(range: snapshot.range, interval: snapshot.interval,
                                 through: snapshot.through, usage: snapshot.usage, quality: snapshot.quality,
                                 buckets: snapshot.buckets, models: snapshot.models,
                                 projects: projects, sessions: sessions)
    }

    func indexedChats(cutoff: Date?) -> [IndexedChatUsage] {
        let end = snapshot.through
        #if CODERIM_RUST_ACCOUNTING
        if let catalog, let rows = catalog.indexed(threads: threads, cutoff: cutoff, through: end) { return rows }
        #endif
        let detailedIDs = Set(snapshot.sessions.map(\.id))
        return threads.compactMap { thread -> IndexedChatUsage? in
            guard let tokens = thread.indexedTokens, tokens > 0,
                  !FileManager.default.fileExists(atPath: thread.rollout.path) else { return nil }
            let id = UsageStorageIdentity.digest(thread.id)
            guard !detailedIDs.contains(id) else { return nil }
            // An index counter covers the entire chat. After Clear Local History,
            // it cannot be sliced at the cutoff, so omit any chat that began earlier.
            if let cutoff {
                guard let createdAt = thread.createdAt, createdAt > cutoff else { return nil }
            }
            if let updatedAt = thread.updatedAt, updatedAt > end { return nil }
            return IndexedChatUsage(id: id, title: thread.displayTitle,
                                    totalTokens: tokens, updatedAt: thread.updatedAt)
        }.sorted(by: Self.ordered)
    }

    fileprivate static func ordered(_ lhs: IndexedChatUsage, _ rhs: IndexedChatUsage) -> Bool {
        if lhs.updatedAt != rhs.updatedAt {
            return (lhs.updatedAt ?? .distantPast) > (rhs.updatedAt ?? .distantPast)
        }
        return lhs.id < rhs.id
    }
}

#if CODERIM_RUST_ACCOUNTING
private final class NativeCatalog {
    private let handle: OpaquePointer

    init?(threads: [CodexStore.Thread]) {
        guard let handle = cr_analytics_catalog_new() else { return nil }
        self.handle = handle
        for thread in threads {
            var id = thread.id
            let flags: UInt8 = (thread.createdAt == nil ? 0 : 1) | (thread.updatedAt == nil ? 0 : 2)
                | ((thread.indexedTokens ?? 0) > 0 ? 4 : 0)
            let ok = id.withUTF8 {
                cr_analytics_catalog_add(handle, $0.baseAddress, $0.count, flags,
                    thread.createdAt?.timeIntervalSinceReferenceDate ?? 0,
                    thread.updatedAt?.timeIntervalSinceReferenceDate ?? 0)
            }
            guard ok == 1 else { return nil }
        }
    }

    deinit { cr_analytics_catalog_free(handle) }

    func match(_ key: String, detailed: Bool) -> Int? {
        var key = key
        let i = key.withUTF8 { cr_analytics_catalog_match(handle, $0.baseAddress, $0.count, detailed) }
        return i >= 0 ? i : nil
    }

    private final class Selection {
        let threads: [CodexStore.Thread]
        var rows: [IndexedChatUsage] = []
        init(_ threads: [CodexStore.Thread]) { self.threads = threads }
    }

    func indexed(threads: [CodexStore.Thread], cutoff: Date?, through: Date) -> [IndexedChatUsage]? {
        let selection = Selection(threads)
        let status = cr_analytics_catalog_indexed(handle, cutoff?.timeIntervalSinceReferenceDate ?? 0,
            cutoff != nil, through.timeIntervalSinceReferenceDate, Date.distantPast.timeIntervalSinceReferenceDate,
            Unmanaged.passUnretained(selection).toOpaque(), { context, row in
                guard let context else { return false }
                let selection = Unmanaged<Selection>.fromOpaque(context).takeUnretainedValue()
                return !FileManager.default.fileExists(atPath: selection.threads[row].rollout.path)
            }, { context, row, digest in
                guard let context, let id = UsageStorageIdentity.string(digest) else { return }
                let selection = Unmanaged<Selection>.fromOpaque(context).takeUnretainedValue()
                let thread = selection.threads[row]
                if let tokens = thread.indexedTokens {
                    selection.rows.append(IndexedChatUsage(id: id, title: thread.displayTitle,
                        totalTokens: tokens, updatedAt: thread.updatedAt))
                }
            })
        if status == 2 { return selection.rows.sorted(by: CodexAnalyticsNames.ordered) }
        return status == 1 ? selection.rows : nil
    }
}
#endif
