import CoreFoundation
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// One entry in `~/.claude/sessions/<pid>.json`, as Claude Code writes it.
///
/// Kept separate from `AgentSession` because it carries things only the Claude
/// monitor needs — the pid and process start time used to tell a live session
/// from a file a crashed one left behind.
struct ClaudeSessionRecord {
    let pid: Int32
    /// Roughly when the process started. Only used to notice a recycled pid.
    let startedAt: Date?
    /// The session's own id, which is what names its transcript.
    let sessionID: String?
    /// Where it is running. The transcript is filed under this.
    let cwd: String
    /// Whether the record said anything the monitor understands about what the
    /// session is doing.
    ///
    /// False for every session the Claude desktop app hosts: Claude Code fills
    /// `status` in from its terminal interface, which a desktop session does
    /// not have. That is the flag that sends the monitor to the transcript
    /// instead — see `ClaudeTranscript`.
    let reportsStatus: Bool
    let session: AgentSession

    init?(data: Data) {
        #if CODERIM_RUST_ACCOUNTING
        var row = CRClaudeRegistryRecord()
        let result = data.withUnsafeBytes {
            cr_claude_registry_record($0.bindMemory(to: UInt8.self).baseAddress, $0.count, &row)
        }
        if result == 1 { return nil }
        if result == 2 {
            func text(_ field: CRClaudeNotchText) -> String? {
                guard field.offset >= 0 else { return nil }
                let start = data.startIndex + field.offset
                return String(decoding: data[start..<(start + field.count)], as: UTF8.self)
            }
            guard let cwd = text(row.cwd) else { return nil }
            let state: AgentSession.State = switch row.state {
            case 3: .waiting
            case 2: .busy
            default: .idle
            }
            let surface = switch row.surface {
            case 1: "Desktop"
            case 2: "VS Code"
            case 3: "Agent"
            default: "Terminal"
            }
            self.init(pid: row.pid, cwd: cwd, sessionID: text(row.sessionID), name: text(row.name),
                      surface: surface, state: state, reportsStatus: row.state != 0,
                      waitingFor: text(row.waitingFor),
                      updatedAt: row.updatedAt.isNaN ? nil : Date(timeIntervalSince1970: row.updatedAt),
                      startedAt: row.startedAt.isNaN ? nil : Date(timeIntervalSince1970: row.startedAt))
            return
        }
        #endif
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        self.init(json: object)
    }

    /// Decoded leniently on purpose: the file is written by another program on
    /// its own release schedule, and an unknown field must never cost us a
    /// session we could have shown.
    init?(json: [String: Any]) {
        guard let number = json["pid"] as? NSNumber,
              CFGetTypeID(number) != CFBooleanGetTypeID(),
              let pid = Int32(exactly: number.doubleValue), pid > 0,
              let cwd = json["cwd"] as? String,
              !cwd.isEmpty, cwd.utf8.count <= 4_096, !cwd.contains("\0")
        else { return nil }

        let raw = json["status"] as? String
        let tempo = json["tempo"] as? String        // the normalised form, when present
        let state: AgentSession.State
        // `reportsStatus` is about whether the record *said* something, not
        // about what it said: a word neither of us knows is no more use than no
        // word at all, and both are better answered by the transcript.
        let reportsStatus: Bool
        switch (tempo, raw) {
        case ("blocked", _), (_, "waiting"): (state, reportsStatus) = (.waiting, true)
        case ("active", _), (_, "busy"):     (state, reportsStatus) = (.busy, true)
        case ("idle", _), (_, "idle"):       (state, reportsStatus) = (.idle, true)
        default:                             (state, reportsStatus) = (.idle, false)
        }

        let updatedAt = Self.timestamp(json["statusUpdatedAt"])
            ?? Self.timestamp(json["updatedAt"])

        let startedAt = Self.timestamp(json["startedAt"])
            ?? (json["procStart"] as? String).flatMap(Self.parseProcStart)
        self.init(pid: pid, cwd: cwd, sessionID: json["sessionId"] as? String,
                  name: json["name"] as? String, surface: Self.surface(json["entrypoint"] as? String),
                  state: state, reportsStatus: reportsStatus,
                  waitingFor: (json["waitingFor"] as? String) ?? (json["needs"] as? String),
                  updatedAt: updatedAt, startedAt: startedAt)
    }

    private init(pid: Int32, cwd: String, sessionID: String?, name: String?, surface: String,
                 state: AgentSession.State, reportsStatus: Bool, waitingFor: String?,
                 updatedAt: Date?, startedAt: Date?) {
        self.pid = pid
        self.sessionID = sessionID
        self.cwd = cwd
        self.reportsStatus = reportsStatus
        self.startedAt = startedAt

        let folder = (cwd as NSString).lastPathComponent
        self.session = AgentSession(
            id: "claude.\(pid)",
            name: name ?? folder,
            detail: "\(surface) · \(folder)",
            state: state, waitingFor: waitingFor,
            // `startedAt` before the clock, because a desktop record carries
            // neither `statusUpdatedAt` nor `updatedAt` and `Date()` is a
            // different answer on every rescan — which makes the session look
            // changed twice a second and sets the notch animating over and
            // over. When the transcript is readable it replaces this anyway;
            // this is what holds still until it is.
            since: updatedAt ?? self.startedAt ?? Date(),
            processID: pid, usageSessionID: self.sessionID, workingDirectory: cwd,
            projectKey: folder,
            transcriptID: sessionID
        )
    }

    /// The same session, in a state read from somewhere other than the record.
    ///
    /// `waitingFor` is dropped on purpose: the only states that reach here come
    /// from the transcript, and the transcript cannot see a permission prompt.
    func session(state: AgentSession.State, since: Date, followUps: Int = 0,
                 toolCalls: Int = 0, details: ModelDetails? = nil) -> AgentSession {
        AgentSession(id: session.id, name: session.name, detail: session.detail,
                     state: state, waitingFor: nil, since: since, processID: pid, usageSessionID: sessionID,
                     workingDirectory: cwd, projectKey: session.projectKey, followUps: followUps,
                     toolCalls: toolCalls, transcriptID: session.transcriptID, details: details)
    }

    private static func timestamp(_ value: Any?) -> Date? {
        guard let number = value as? NSNumber,
              CFGetTypeID(number) != CFBooleanGetTypeID() else { return nil }
        let seconds = number.doubleValue / 1_000
        guard seconds.isFinite, (0...253_402_300_799).contains(seconds) else { return nil }
        return Date(timeIntervalSince1970: seconds)
    }

    static func surface(_ entrypoint: String?) -> String {
        switch entrypoint {
        case "claude-desktop", "claude-desktop-3p": return "Desktop"
        case "claude-vscode":                       return "VS Code"
        case "local-agent":                         return "Agent"
        default:                                    return "Terminal"
        }
    }

    /// `procStart` looks like "Fri Aug 28 05:15:20 2026" — a ctime string, in
    /// **UTC**, with the day of month space-padded on single-digit days.
    static func parseProcStart(_ text: String) -> Date? {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(identifier: "UTC")
        formatter.dateFormat = "EEE MMM d HH:mm:ss yyyy"
        let collapsed = text.split(separator: " ", omittingEmptySubsequences: true).joined(separator: " ")
        return formatter.date(from: collapsed)
    }
}
