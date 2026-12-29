// Test fixture from CodeRim v2.1.41. Only the session model and the pure
// snapshot projection are needed to reproduce the previous Apple wire format.
// Sources/CodeRim/Notch/AgentSession.swift
import Darwin
import Foundation

/// Model metadata reported by the provider, independent of its registry or database format.
struct ModelDetails: Equatable, Sendable {
    var model: String?
    var effort: String?
    var fast = false
    var daybreak = false

    var isEmpty: Bool { model == nil && effort == nil && !fast && !daybreak }
}

struct AgentSession: Identifiable, Equatable, Sendable {
    /// What the session is doing right now.
    enum State: Equatable, Sendable {
        case busy
        case waiting
        case idle
        /// The catalog knows the task, but no live runtime evidence is available.
        case unavailable
    }

    struct ParentThread: Equatable, Sendable {
        let id: String
        let title: String
    }

    let id: String
    /// What to call it in the tooltip.
    let name: String
    /// The quieter second line — where it is running, or what it is doing.
    let detail: String
    let state: State
    /// Set while `waiting`: what it wants from you.
    let waitingFor: String?
    /// When it entered its current state.
    let since: Date
    /// Used only for SessionFocus; database/log-only providers may have no process, and Codex uses its
    /// thread ID.
    let processID: pid_t?
    /// The original Codex thread ID, without the display model's profile prefix.
    let codexThreadID: String?
    let parentThread: ParentThread?
    /// Project basename supplied by the monitor, when available.
    let projectKey: String?
    /// Instructions queued while this turn was already running.
    let followUps: Int
    /// Tool calls observed in the current turn.
    let toolCalls: Int
    /// The id the agent files its own transcript and hooks under, when it
    /// differs from `id`. Claude Code's hooks name sessions this way.
    let transcriptID: String?
    /// The agent says it is summarising its own context right now.
    let isCompacting: Bool
    /// Stable host identity supplied by the collector; nil means this machine.
    let remoteHostID: String?
    /// Transcript identity for providers whose UI row is keyed by a process.
    let usageSessionID: String?
    /// Where a process-based session runs; lets a terminal find its tab.
    let workingDirectory: String?
    let details: ModelDetails?
    var isRemote: Bool { remoteHostID != nil }
    var locationDescription: String? {
        guard isRemote else { return nil }
        return state == .unavailable
            ? "Remote task · live status unavailable" : "Remote task"
    }

    /// Navigation metadata is optional for providers without a destination.
    init(
        id: String,
        name: String,
        detail: String,
        state: State,
        waitingFor: String?,
        since: Date,
        processID: pid_t? = nil,
        codexThreadID: String? = nil,
        parentThread: ParentThread? = nil,
        remoteHostID: String? = nil,
        usageSessionID: String? = nil,
        workingDirectory: String? = nil,
        projectKey: String? = nil,
        followUps: Int = 0,
        toolCalls: Int = 0,
        transcriptID: String? = nil,
        isCompacting: Bool = false,
        details: ModelDetails? = nil
    ) {
        self.id = id
        self.name = name
        self.detail = detail
        self.state = state
        self.waitingFor = waitingFor
        self.since = since
        self.processID = processID
        self.codexThreadID = codexThreadID
        self.parentThread = parentThread
        self.usageSessionID = usageSessionID
        self.workingDirectory = workingDirectory
        let host = remoteHostID?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.remoteHostID = host == nil || host == "" || host == "local" ? nil : host
        self.projectKey = projectKey
        self.followUps = followUps
        self.toolCalls = toolCalls
        self.transcriptID = transcriptID
        self.isCompacting = isCompacting
        self.details = details
    }
}

extension AgentSession {
    /// The same session with what it runs on filled in.
    func with(details: ModelDetails?, toolCalls: Int? = nil) -> AgentSession {
        AgentSession(id: id, name: name, detail: detail, state: state, waitingFor: waitingFor, since: since,
                     processID: processID, codexThreadID: codexThreadID, parentThread: parentThread,
                     remoteHostID: remoteHostID, usageSessionID: usageSessionID,
                     workingDirectory: workingDirectory, projectKey: projectKey, followUps: followUps,
                     toolCalls: toolCalls ?? self.toolCalls,
                     transcriptID: transcriptID, isCompacting: isCompacting, details: details)
    }

    /// The same session under another display name.
    func renamed(_ name: String) -> AgentSession {
        AgentSession(id: id, name: name, detail: detail, state: state, waitingFor: waitingFor, since: since,
                     processID: processID, codexThreadID: codexThreadID, parentThread: parentThread,
                     remoteHostID: remoteHostID, usageSessionID: usageSessionID,
                     workingDirectory: workingDirectory, projectKey: projectKey, followUps: followUps, toolCalls: toolCalls,
                     transcriptID: transcriptID, isCompacting: isCompacting, details: details)
    }
}

// Sources/CodeRim/Services/MobileConnectionStore.swift
enum LegacyProjection {
    static func snapshot(_ snapshot: CompanionSnapshot, sessions: [String: [AgentSession]], shareTitles: Bool,
                         now: Date = Date()) -> MobileSnapshot {
        let providers = snapshot.evaluated(at: now).providers.filter(\.enabled).prefix(100).map { provider in
            let windows = provider.limits.windows
            let headline = provider.limits.headline
            let ordered = headline.map { first in [first] + windows.filter { $0.id != first.id } } ?? windows
            let rawTokens = provider.localUsage?.totals[CompanionPeriod.today.rawValue]?.totalTokens
            let tokens = rawTokens.flatMap { $0 >= 0 && $0 <= 9_007_199_254_740_991 ? $0 : nil }
            return MobileProvider(id: provider.id, name: String(provider.name.prefix(32)), state: provider.limits.state.rawValue,
                windows: ordered.prefix(2).map { MobileUsageWindow(name: String($0.name.prefix(32)),
                    remainingPercent: $0.usedPercent.flatMap { $0.isFinite && (0...100).contains($0) ? 100 - $0 : nil },
                    resetsAt: $0.resetsAt?.timeIntervalSince1970) },
                todayTokens: tokens, localState: provider.localUsage?.state.rawValue ?? "unavailable",
                updatedAt: provider.limits.updatedAt?.timeIntervalSince1970)
        }
        let selected = Set(providers.map(\.id))
        let active = sessions.filter { selected.contains($0.key) }.flatMap { provider, values in
            values.map { session -> MobileSession in
                let phase: MobileSession.Phase = switch session.state {
                case .busy: .working
                case .waiting: .waiting
                case .idle: .idle
                case .unavailable: .unavailable
                }
                return MobileSession(providerID: provider, phase: phase,
                    title: shareTitles ? String(session.detail.prefix(60)) : "",
                    since: session.since == .distantPast ? nil : session.since.timeIntervalSince1970)
            }
        }.sorted { a, b in
            let rank: [MobileSession.Phase: Int] = [.waiting: 0, .working: 1, .idle: 2, .unavailable: 3]
            if rank[a.phase] != rank[b.phase] { return rank[a.phase, default: 3] < rank[b.phase, default: 3] }
            return (a.since ?? 0) > (b.since ?? 0)
        }
        return MobileSnapshot(generatedAt: now.timeIntervalSince1970, providers: providers, sessions: Array(active.prefix(64)))
    }
}
