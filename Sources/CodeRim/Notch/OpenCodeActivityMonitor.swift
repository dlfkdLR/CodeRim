import Combine
import CSQLite
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// What OpenCode sessions are doing, read from its own database.
///
/// OpenCode keeps every message in `opencode.db`, and it records both ends of a
/// turn itself: a user message when the turn starts and `time.completed` on the
/// assistant's reply when it ends. A session whose last reply has no
/// `completed` is working. It also stamps `time_compacting` on the session
/// while it summarises its context, which is the one place a compaction is
/// visible *as it happens* — no hook needed.
@MainActor
final class OpenCodeActivityMonitor: ObservableObject, AgentActivityMonitor {
    @Published private(set) var sessions: [AgentSession] = []
    var sessionsPublisher: AnyPublisher<[AgentSession], Never> { $sessions.eraseToAnyPublisher() }

    private let database: URL
    private let location: SQLiteStore.Location
    private let interval: TimeInterval
    private var previousQueryWasEmpty = false
    private var timer: Timer?
    private var scan: Task<Void, Never>?

    init(database: URL = OpenCodeActivityMonitor.defaultDatabase, interval: TimeInterval = 2) {
        self.database = database
        self.location = SQLiteStore.Location(path: database.path)
        self.interval = interval
    }

    static var defaultDatabase: URL {
        URL(fileURLWithPath: NSHomeDirectory())
            .appendingPathComponent(".local/share/opencode/opencode.db")
    }

    func start() {
        stop()
        rescan()
        let timer = Timer(timeInterval: interval, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.rescan() }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    func stop() {
        timer?.invalidate()
        timer = nil
        scan?.cancel()
        scan = nil
    }

    private func rescan() {
        guard scan == nil else { return }
        let database = database
        let location = location
        let checkEmpty = previousQueryWasEmpty
        scan = Task { [weak self] in
            let found = await Task.detached(priority: .utility) {
                Self.scan(database: database, now: Date(), checkEmpty: checkEmpty, location: location)
            }.value
            guard let self, !Task.isCancelled else { return }
            previousQueryWasEmpty = found.empty
            if found.sessions != sessions { sessions = found.sessions }
            scan = nil
        }
    }

    /// Sessions touched within the last six hours. A turn with no end after
    /// that is one a crashed client left open, not one still running.
    nonisolated static let horizon: TimeInterval = 6 * 60 * 60
    /// How long a finished session stays listed, so completion detection can
    /// see `busy` become `idle`.
    nonisolated static let lingerAfterFinish: TimeInterval = 90

    private nonisolated static let recentSessions =
        "FROM session s WHERE s.time_archived IS NULL AND s.parent_id IS NULL AND s.time_updated > ?"
    private nonisolated static let emptyQuery = "SELECT 1 \(recentSessions) LIMIT 1"
    private nonisolated static let activityQuery = """
            SELECT s.id, s.directory, s.title, COALESCE(s.time_compacting, 0),
              COALESCE((SELECT json_extract(m.data,'$.role') FROM message m
                        WHERE m.session_id = s.id ORDER BY m.time_created DESC, m.id DESC LIMIT 1), ''),
              COALESCE((SELECT json_extract(m.data,'$.time.created') FROM message m
                        WHERE m.session_id = s.id AND json_extract(m.data,'$.role') = 'user'
                        ORDER BY m.time_created DESC, m.id DESC LIMIT 1), 0),
              COALESCE((SELECT json_extract(m.data,'$.time.completed') FROM message m
                        WHERE m.session_id = s.id AND json_extract(m.data,'$.role') = 'assistant'
                        ORDER BY m.time_created DESC, m.id DESC LIMIT 1), 0)
            \(recentSessions)
            ORDER BY s.time_updated DESC LIMIT 32
            """

    nonisolated static func read(database: URL, now: Date = Date()) -> [AgentSession] {
        scan(database: database, now: now, checkEmpty: false).sessions
    }

    nonisolated static func scan(database: URL, now: Date, checkEmpty: Bool, location: SQLiteStore.Location? = nil)
        -> (sessions: [AgentSession], empty: Bool) {
        guard let db = SQLiteStore.open(database, location: location) else { return ([], true) }
        defer { sqlite3_close(db) }
        let cutoff = Int((now.timeIntervalSince1970 - horizon) * 1000)
        #if CODERIM_RUST_ACCOUNTING
        var sessions = [AgentSession]()
        let seen = withUnsafeMutablePointer(to: &sessions) { output in
            cr_opencode_activity_read(UnsafeMutableRawPointer(db), activityQuery, checkEmpty ? emptyQuery : "", String(cutoff),
                now.timeIntervalSinceReferenceDate, Date.timeIntervalBetween1970AndReferenceDate,
                lingerAfterFinish, output, { text in
                    Double(String(cString: text)) ?? 0
                }, { context, row in
                    let session = OpenCodeActivityMonitor.session(
                        id: String(cString: row.id), directory: String(cString: row.directory),
                        title: String(cString: row.title), busy: row.busy != 0,
                        since: row.since, compacting: row.compacting != 0)
                    context.assumingMemoryBound(to: [AgentSession].self).pointee.append(session)
                })
        }
        return (sessions, seen == 0)
        #else
        let rows = SQLiteStore.rows(in: db, sql: activityQuery, columns: 7, bindings: [String(cutoff)])
        return (rows.compactMap { session(from: $0, now: now) }, rows.isEmpty)
        #endif
    }

    nonisolated static func session(from row: [String], now: Date) -> AgentSession? {
        guard row.count == 7 else { return nil }
        let (id, directory, title) = (row[0], row[1], row[2])
        let compacting = Double(row[3]) ?? 0
        let lastRole = row[4]
        let userCreated = (Double(row[5]) ?? 0) / 1000
        let completed = (Double(row[6]) ?? 0) / 1000

        // Working: the person spoke last, or the assistant's last reply has no
        // end yet. A reply completed *before* the latest user message belongs
        // to the previous turn.
        let working = lastRole == "user" || (completed == 0 && lastRole == "assistant")
            || completed < userCreated
        if working || compacting > 0 {
            guard userCreated > 0 else { return nil }
            return session(id: id, directory: directory, title: title, busy: true,
                           since: userCreated, compacting: compacting > 0)
        }
        guard now.timeIntervalSince(Date(timeIntervalSince1970: completed)) < lingerAfterFinish else { return nil }
        return session(id: id, directory: directory, title: title, busy: false,
                       since: completed, compacting: false)
    }

    private nonisolated static func session(id: String, directory: String, title: String,
                                            busy: Bool, since: Double, compacting: Bool) -> AgentSession {
        let folder = (directory as NSString).lastPathComponent
        let project = folder.isEmpty || folder == "/" ? title : folder
        return AgentSession(id: "opencode.\(id)", name: project, detail: title, state: busy ? .busy : .idle,
                            waitingFor: nil, since: Date(timeIntervalSince1970: since),
                            projectKey: project, isCompacting: compacting)
    }
}
