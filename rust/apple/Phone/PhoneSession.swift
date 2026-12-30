import ActivityKit
import CodeRimApple
import Foundation
import SwiftUI

struct Screen: Decodable, Sendable {
    struct Choice: Decodable, Identifiable, Sendable {
        let id, name: String
        let symbol: String?
        let online: Bool?
        let selected: Bool
        let lastSeen: Double?
    }
    struct Choices: Decodable, Sendable {
        let devices, services, filters: [Choice]
        let all: Bool
    }
    let connectionID, origin, notice, relayNotice: String?
    let warning, push, permitted, offline, suppressed, needsRemoval: Bool
    let refreshSeconds: Int
    let lastRefresh: Double?
    let choices: Choices?
    let card: Card?
    let state: Wire?
}

struct Frame: Decodable {
    struct Work: Decodable {
        struct VaultWrite: Decodable { let stored: String? }
        let id: UInt64
        let request: HTTPCall?
        let vault: VaultWrite?
        let activity: String
        let update: Bool
    }
    let work: Work
    let screen: Screen
    let activityRecord: String?
}

/// The Rust session owns credentials, pending request serials and transitions.
/// Its Swift owner never stores a second copy of the whole state machine.
final class PhoneSession {
    private let id: UInt64
    private static func call<Output: Decodable>(_ options: Wire, _ body: Data, _ type: Output.Type) throws -> Output {
        try AppleBridge.sync(UInt32(CODERIM_PHONE_SESSION), options, body: body, as: type)
    }
    init() throws {
        struct Open: Decodable { let session: UInt64 }
        id = try Self.call(["action": "open"], Data(), Open.self).session
    }
    deinit {
        let _: Wire? = try? Self.call(["action": "close", "session": .integer(Int64(id))], Data(), Wire.self)
    }
    func step(_ fields: [String: Wire], context: Wire, data: Data = Data()) throws -> Frame {
        var event = fields
        event["session"] = .integer(Int64(id))
        event["context"] = context
        event["korean"] = .bool(Client.korean)
        return try Self.call(.object(event), data, Frame.self)
    }
}

@MainActor
final class PhoneModel: ObservableObject {
    enum SelectionKind: String { case device, provider }

    @Published private(set) var screen: Screen?
    @Published private(set) var busy = false
    @Published private(set) var restored = false
    @Published private(set) var active = false
    @Published private(set) var pushPhase: PushObserver.Phase = .connecting
    @Published var localError: String?

    private let session = try? PhoneSession()
    private let store: any ConnectionStore
    private let activityStore: (any ConnectionStore)?
    private var savedActivity: String?
    private let transport: any HTTPTransport
    private lazy var pushes = PushObserver { [weak self] phase in self?.pushPhase = phase }
    private var foreground = true
    private var restoring = false
    private var refreshing = false
    private var pendingSelection: (kind: SelectionKind, id: String)?
    var selectionBusy: Bool { busy && !refreshing }
    private var observer: Task<Void, Never>?
    private var watch: Task<Void, Never>?
    private var watchedID: String?

    convenience init() {
        #if DEBUG && targetEnvironment(simulator)
        if Fixture.enabled {
            self.init(store: Fixture.shared, activityStore: nil, transport: Fixture.shared)
            return
        }
        #endif
        self.init(store: DeviceVault.shared, activityStore: DeviceVault.activity, transport: HTTPS.shared)
    }

    init(store: any ConnectionStore, activityStore: (any ConnectionStore)?, transport: any HTTPTransport) {
        self.store = store
        self.activityStore = activityStore
        self.transport = transport
    }

    private func current(_ binding: String?) -> Live? {
        guard let binding else { return nil }
        return Live.activities.first { $0.canUpdate(binding) }
    }

    private var context: Wire {
        let activity = current(screen?.connectionID)
        return ["now": .number(Date().timeIntervalSince1970), "foreground": .bool(foreground),
                "active": .bool(activity != nil), "island": activity?.content.state ?? .null,
                "savedActivity": restoring ? (savedActivity.map(Wire.string) ?? .null) : .null,
                "supportsPush": .bool(PushObserver.enabled),
                "pushStartFailed": .bool(pushes.starterFailed),
                "permitted": .bool(ActivityAuthorizationInfo().areActivitiesEnabled)]
    }

    func setForeground(_ value: Bool) {
        foreground = value
        if !value { pendingSelection = nil }
    }

    func retryPushes() {
        guard screen?.push == true, let connection = screen?.connectionID else { return }
        pushes.configure(connection: nil)
        pushes.configure(connection: connection)
    }

    func restore() async {
        guard !restored, !restoring else { return }
        restoring = true
        defer { restoring = false }
        do {
            let stored = try await store.load()
            savedActivity = try await activityStore?.load()
            localError = nil
            if let stored {
                await run(["kind": "restore", "stored": .string(stored)])
            } else {
                await persistActivity(nil)
            }
        } catch {
            // A locked phone must not be treated as a fresh installation.
            // Retry both reads before allowing a new login or an auto-start.
            localError = String(localized: "Unlock the iPhone to read the saved connection.")
            return
        }
        restored = true
        observer = Task { [weak self] in
            for await activity in Live.activityUpdates {
                guard let self else { return }
                if self.screen?.connectionID == activity.attributes.connectionID { self.observe(activity) }
            }
        }
    }

    func refresh() async {
        guard foreground, !busy else { return }
        guard restored else { await restore(); return }
        guard let connection = screen?.connectionID else { return }
        refreshing = true
        await run(["kind": "refresh"])
        refreshing = false
        guard let selection = pendingSelection else { return }
        pendingSelection = nil
        guard !Task.isCancelled, connection == screen?.connectionID else { return }
        await select(selection.kind, id: selection.id)
    }

    // A timer can fire while the computer menu is open. Retain only the
    // latest dashboard choice and let Rust build it against the new revision.
    func select(_ kind: SelectionKind, id: String) async {
        guard foreground, let choices = screen?.choices, screen?.connectionID != nil else { return }
        let options = kind == .device ? choices.devices : choices.services
        guard options.contains(where: { $0.id == id }) else { return }
        if refreshing {
            pendingSelection = (kind, id)
            return
        }
        await run(["kind": "select", "selection": ["kind": .string(kind.rawValue), "id": .string(id)]])
    }

    func send(_ intent: Wire) { Task { await run(intent) } }

    /// Commit Stop and pending sign-out cleanup before waiting on the network.
    /// Ordinary refreshes that preserve the lifecycle record do no writes.
    private func persistActivity(_ record: String?) async {
        guard record != savedActivity, let activityStore else { return }
        do {
            try await activityStore.replace(record)
            savedActivity = record
        } catch {
            if screen?.needsRemoval == true {
                localError = String(localized: "The saved connection is still on this iPhone. Retry before closing CodeRim.")
            } else {
                localError = String(localized: "Could not save the Live Activity preference on this iPhone.")
            }
        }
    }

    /// Finish each work item exactly once, including a failed vault write or
    /// dropped connection. The Rust side determines retries and compensation.
    func run(_ intent: Wire) async {
        guard !busy else { return }
        guard let session else { localError = String(localized: "Restart CodeRim to resume."); return }
        busy = true
        localError = nil
        defer { busy = false }
        do {
            var frame = try session.step(["action": "begin", "intent": intent], context: context)
            while true {
                let before = screen?.connectionID
                screen = frame.screen
                let work = frame.work
                if before != frame.screen.connectionID, work.activity != "stop",
                   let existing = current(frame.screen.connectionID) {
                    observe(existing)
                }
                await persistActivity(frame.activityRecord)
                if work.activity == "stop" { await end(before) }
                if work.activity == "start" || work.update { await update(frame.screen, start: work.activity == "start") }
                pushes.configure(connection: frame.screen.push ? frame.screen.connectionID : nil)
                let serial = Wire.integer(Int64(work.id))
                if let request = work.request {
                    let reply = await transport.send(request)
                    frame = try session.step(["action": "received", "id": serial,
                                              "status": .integer(Int64(reply.status))],
                                             context: context, data: reply.data)
                } else if let vault = work.vault {
                    let saved: Bool
                    do { try await store.replace(vault.stored); saved = true }
                    catch { saved = false }
                    frame = try session.step(["action": "saved", "id": serial, "success": .bool(saved)],
                                             context: context)
                } else {
                    break
                }
            }
        } catch {
            localError = String(localized: "CodeRim could not finish that action. Try again.")
        }
    }

    /// Activity is not Sendable. Resolve its identifier where the system
    /// update runs so no Activity reference crosses actor boundaries.
    private nonisolated static func updateActivity(_ binding: String, state: Wire) async throws {
        let content = try Client.content(state)
        for activity in Live.activities where activity.canUpdate(binding) {
            await activity.update(content)
        }
    }

    private func update(_ screen: Screen, start: Bool) async {
        guard let binding = screen.connectionID, let state = screen.state else { return }
        do {
            if current(binding) != nil {
                try await Self.updateActivity(binding, state: state)
                if let live = current(binding) { observe(live) }
            } else if start {
                let content = try Client.content(state)
                let attributes = CodeRimActivityAttributes(connectionID: binding)
                let activity: Live
                if screen.push, PushObserver.enabled {
                    do { activity = try Live.request(attributes: attributes, content: content, pushType: .token) }
                    catch { activity = try Live.request(attributes: attributes, content: content, pushType: nil) }
                } else {
                    activity = try Live.request(attributes: attributes, content: content, pushType: nil)
                }
                observe(activity)
            } else {
                active = false
            }
        } catch {
            localError = String(localized: "Live Activity unavailable. Check Settings and try again.")
        }
    }

    private func observe(_ activity: Live) {
        guard let connection = screen?.connectionID, activity.canUpdate(connection) else { return }
        if screen?.push == true { pushes.attach(activity) }
        active = true
        guard watchedID != activity.id else { return }
        watchedID = activity.id
        watch?.cancel()
        watch = Task { [weak self] in
            for await state in activity.activityStateUpdates {
                guard !Task.isCancelled else { return }
                if state == .dismissed || state == .ended {
                    self?.pushes.remove(activity.id)
                    self?.active = false
                    self?.watchedID = nil
                    break
                }
            }
        }
    }

    private func end(_ binding: String?) async {
        watch?.cancel()
        watchedID = nil
        pushes.removeActivities()
        if let binding {
            for activity in Live.activities where activity.attributes.connectionID == binding {
                await activity.end(nil, dismissalPolicy: .immediate)
            }
        }
        active = false
    }
}
