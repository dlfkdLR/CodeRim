import CSQLite
import Foundation

let url = URL(fileURLWithPath: CommandLine.arguments[1])
let now = Date(timeIntervalSince1970: 1_800_000_000)
let milliseconds = 1_800_000_000_000 as Int64
var db: OpaquePointer?
precondition(sqlite3_open(url.path, &db) == SQLITE_OK)
defer { sqlite3_close(db) }

@MainActor
func execute(_ sql: String) {
    precondition(sqlite3_exec(db, sql, nil, nil, nil) == SQLITE_OK)
}

var snapshots = [[[String]]]()
#if CODERIM_RUST_ACCOUNTING
let location = SQLiteStore.Location(path: url.path)
var empty = false
#endif

@MainActor
func observe(_ seconds: Double = 0) {
    let date = now.addingTimeInterval(seconds)
    #if CODERIM_RUST_ACCOUNTING
    let result = OpenCodeActivityMonitor.scan(database: url, now: date, checkEmpty: empty, location: location)
    empty = result.empty
    let sessions = result.sessions
    #else
    let sessions = OpenCodeActivityMonitor.read(database: url, now: date)
    #endif
    snapshots.append(sessions.map {
        [$0.id, $0.name, $0.detail, $0.projectKey ?? "", String(describing: $0.state),
         String($0.since.timeIntervalSinceReferenceDate.bitPattern), String($0.isCompacting)]
    })
}

execute("""
    PRAGMA journal_mode=WAL;
    CREATE TABLE session(id TEXT PRIMARY KEY, directory TEXT, title TEXT, parent_id TEXT,
                         time_updated INTEGER, time_compacting INTEGER, time_archived INTEGER);
    CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, time_updated INTEGER, data TEXT);
    """)
observe()
observe()
execute("BEGIN IMMEDIATE")
for index in 0..<48 {
    let id = "s\(index)"
    let directory = index.isMultiple(of: 3) ? "/" : "/work/도구\(index)"
    let title = index.isMultiple(of: 2) ? "café \(index)" : "cafe\u{301} \(index)"
    let parent = index.isMultiple(of: 7) ? "'other'" : "NULL"
    let compacting = index.isMultiple(of: 9) ? "1" : "NULL"
    let archived = index.isMultiple(of: 11) ? "0" : "NULL"
    let created = milliseconds - 101_000
    let completed = milliseconds - 90_000 + Int64(index % 5 - 2)
    execute("""
        INSERT INTO session VALUES('\(id)','\(directory)','\(title)',\(parent),
                                   \(milliseconds - Int64(index)),\(compacting),\(archived));
        INSERT INTO message VALUES('a\(id)','\(id)',1,1,'{"role":"user","time":{"created":\(created)}}');
        INSERT INTO message VALUES('b\(id)','\(id)',1,1,'{"role":"assistant","time":{"completed":\(completed)}}');
        """)
}
observe()
execute("COMMIT")
for offset in [-90.0, -0.002, -0.001, 0, 0.001, 0.002, 90.0, 21_599.999, 21_600.0] {
    observe(offset)
}
execute("CREATE INDEX recent ON session(time_updated DESC); CREATE INDEX turn ON message(session_id,time_created DESC,id DESC)")
observe()
execute("BEGIN IMMEDIATE; DELETE FROM session; SAVEPOINT inside; DELETE FROM message")
observe()
execute("ROLLBACK TO inside; ROLLBACK")
observe()
execute("INSERT INTO message VALUES('broken','s3',4,4,'malformed')")
observe()
execute("DELETE FROM message WHERE id='broken'; ALTER TABLE message RENAME TO restored")
observe()
execute("ALTER TABLE restored RENAME TO message")
observe()
execute("DELETE FROM session; DELETE FROM message")
observe()
execute("""
    INSERT INTO session VALUES('restored','/','復元',NULL,\(milliseconds),0,NULL);
    INSERT INTO message VALUES('m','restored',4,4,'{"role":"user","time":{"created":"0x1.2p40"}}');
    """)
observe()
let bytes = try JSONSerialization.data(withJSONObject: snapshots)
FileHandle.standardOutput.write(bytes)
