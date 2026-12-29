import ActivityKit
import Foundation

/// Push is an explicit signing capability. The local preview never asks for
/// an APNs token, even when the connected relay supports push-to-start.
@MainActor
final class PushObserver {
    #if CODERIM_HAS_PUSH && !targetEnvironment(simulator)
    static let enabled = true
    #else
    static let enabled = false
    #endif
    private var binding: String?
    private var starter: Task<Void, Never>?
    private var activities: [String: Task<Void, Never>] = [:]
    private var pending: [String: Task<Void, Never>] = [:]
    private var latest: [String: Data] = [:]
    enum Phase { case connecting, failed, registered }
    private let report: (Phase) -> Void
    private var status: [String: Phase] = [:] {
        didSet {
            if status.values.contains(.failed) { report(.failed) }
            else if status[""] != nil && !status.values.contains(.connecting) { report(.registered) }
            else { report(.connecting) }
        }
    }
    var starterFailed: Bool { status[""] == .failed }

    init(report: @escaping (Phase) -> Void) { self.report = report }

    func configure(connection: String?) {
        guard Self.enabled else { return }
        if binding != connection {
            binding = connection
            starter?.cancel()
            removeActivities()
            pending[""]?.cancel()
            pending[""] = nil
            latest[""] = nil
            status.removeAll()
            guard let connection else { return }
            starter = Task { [weak self] in
                if let token = Live.pushToStartToken { self?.schedule(token, "", connection) }
                for await token in Live.pushToStartTokenUpdates {
                    guard !Task.isCancelled, let self else { return }
                    self.schedule(token, "", connection)
                }
            }
        }
        guard let connection else { return }
        let active = Live.activities.filter { $0.canUpdate(connection) }
        for id in Array(activities.keys) where !active.contains(where: { $0.id == id }) { remove(id) }
        for activity in active { attach(activity) }
    }

    func attach(_ activity: Live) {
        guard let connection = binding, activity.canUpdate(connection), activities[activity.id] == nil else { return }
        status[activity.id] = .connecting
        activities[activity.id] = Task { [weak self] in
            guard !Task.isCancelled, activity.canUpdate(connection) else { return }
            if let token = activity.pushToken { self?.schedule(token, activity.id, connection) }
            for await token in activity.pushTokenUpdates {
                guard !Task.isCancelled, activity.canUpdate(connection), let self else { return }
                self.schedule(token, activity.id, connection)
            }
        }
    }

    func remove(_ id: String) {
        activities.removeValue(forKey: id)?.cancel()
        pending.removeValue(forKey: id)?.cancel()
        latest[id] = nil
        status[id] = nil
    }
    func removeActivities() { for id in Array(activities.keys) { remove(id) } }

    nonisolated static func registration(_ token: Data, _ id: String) -> Wire {
        let hex = Wire.string(token.map { String(format: "%02x", $0) }.joined())
        return id.isEmpty ?
            ["kind": "startToken", "pushToken": hex] :
            ["kind": "register", "activityID": .string(id), "pushToken": hex]
    }

    /// Rust supplies the retry budget. Every attempt re-reads the binding
    /// so neither token rotation nor changing accounts can replay old work.
    static func submit(_ command: Wire, connection: String, store: any ConnectionStore,
                       transport: any HTTPTransport, current: () -> Bool,
                       wait: (Int) async throws -> Void = { try await Task.sleep(for: .seconds($0)) }) async -> Bool {
        var attempt = 0
        while !Task.isCancelled, current() {
            let reply: HTTPReply
            do {
                guard let stored = try await store.load(), !Task.isCancelled, current(),
                      let call = try? Client.prepare(command, stored: stored, connectionID: connection)
                else { return false }
                reply = await transport.send(call)
            } catch {
                reply = .offline
            }
            guard !Task.isCancelled, current(),
                  let result = try? Client.receive(command, reply: reply, attempt: attempt) else { return false }
            if result.accepted { return true }
            guard let delay = result.retryAfter else { return false }
            attempt += 1
            do { try await wait(delay) } catch { return false }
        }
        return false
    }

    private func schedule(_ token: Data, _ id: String, _ connection: String) {
        guard binding == connection, latest[id] != token else { return }
        latest[id] = token
        pending[id]?.cancel()
        status[id] = .connecting
        let command = Self.registration(token, id)
        pending[id] = Task { [weak self] in
            let current = { [weak self] in
                self?.binding == connection && self?.latest[id] == token
            }
            let accepted = await Self.submit(command, connection: connection, store: DeviceVault.shared,
                                             transport: HTTPS.shared, current: current)
            guard !Task.isCancelled, current() else { return }
            self?.status[id] = accepted ? .registered : .failed
            self?.pending[id] = nil
        }
    }
}
