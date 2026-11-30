import Combine
import CodeRimShared
import Foundation
import SystemConfiguration
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// The iPhone connection owns its monitors, so hiding the Mac notch cannot stop phone updates.
@MainActor
final class MobileConnectionStore: ObservableObject {
    static let shared = MobileConnectionStore()
    @Published private(set) var isConnected = false
    @Published private(set) var isBusy = false
    @Published private(set) var status = "Not connected"
    @Published private(set) var errorMessage: String?
    @Published private(set) var lastSentAt: Date?
    @Published private(set) var serverAddress = ""
    /// The QR code the iPhone scans, while a pairing offer is open.
    @Published private(set) var pairingLink: MobilePairingLink?
    @Published private(set) var pairingExpiresAt: Date?
    /// The relay's own notice while it is rationing its free daily allowance.
    @Published private(set) var serverNotice: String?
    /// The relay every CodeRim connects to unless overridden for self-hosting.
    @Published var relayAddress: String {
        didSet { defaults.set(relayAddress, forKey: "mobileRelayURL") }
    }
    @Published var deviceName: String {
        didSet {
            defaults.set(deviceName, forKey: "mobileDeviceName")
            let run = generation
            Task { [weak self] in await self?.sendDeviceName(generation: run) }
        }
    }
    @Published var shareTaskTitles = false {
        didSet { defaults.set(shareTaskTitles, forKey: "mobileShareTaskTitles") }
    }
    private let defaults: UserDefaults
    private let credentials: any MobileCredentialStoring
    private let makeClient: (URL) throws -> any MobileRelayServing
    private let makeMonitors: () -> [String: any AgentActivityMonitor]
    private var credential: MobileCredential?
    private var client: (any MobileRelayServing)?
    private var latestSnapshot: CompanionSnapshot?
    private var loop: Task<Void, Never>?
    private var generation = UUID()
    private var monitors: [String: any AgentActivityMonitor] = [:]
    private var pairingTask: Task<Void, Never>?
    /// The pairing offer currently open. A cancelled pairing's task may still be finishing; it acts only while
    /// its ID is this one, so it can neither connect after Cancel nor clear a newer pairing.
    private var pairingID: UUID?
    private var lastSent: (body: MobileSnapshot, at: Date)?
    private var lastNamed: String?
    private var heartbeat: TimeInterval = 300

    private convenience init() {
        self.init(defaults: .standard, credentials: MobileCredentialStore.shared,
                  makeClient: { try MobileRelayClient(endpoint: $0) }, makeMonitors: MobileConnectionStore.localMonitors)
    }

    init(defaults: UserDefaults, credentials: any MobileCredentialStoring,
         makeClient: @escaping (URL) throws -> any MobileRelayServing,
         makeMonitors: @escaping () -> [String: any AgentActivityMonitor]) {
        self.defaults = defaults; self.credentials = credentials; self.makeClient = makeClient; self.makeMonitors = makeMonitors
        relayAddress = defaults.string(forKey: "mobileRelayURL")
            ?? Bundle.main.object(forInfoDictionaryKey: "CodeRimRelayURL") as? String ?? ""
        // "Mac" was the old default, not a name the person chose. Upgrade existing pairings too.
        let savedName = defaults.string(forKey: "mobileDeviceName")
        if let savedName, savedName != "Mac" { deviceName = savedName }
        else { deviceName = Self.computerName() }
        shareTaskTitles = defaults.bool(forKey: "mobileShareTaskTitles")
        guard defaults.bool(forKey: "mobileRelayPaired") else { return }
        isBusy = true
        Task {
            defer { isBusy = false }
            do {
                // The relay extends a token each time it is used, so the expiry saved at pairing is only
                // where it started; the relay alone decides, with 401, when the iPhone must pair again.
                guard let saved = try await credentials.load() else { return }
                try activate(saved)
            } catch { errorMessage = error.localizedDescription; status = "Reconnect iPhone" }
        }
    }

    func receive(_ snapshot: CompanionSnapshot) { latestSnapshot = snapshot }

    static func computerName() -> String {
        let name = (SCDynamicStoreCopyComputerName(nil, nil) as String?)?.trimmingCharacters(in: .whitespacesAndNewlines)
        return name.flatMap { $0.isEmpty ? nil : String($0.prefix(24)) } ?? "Mac"
    }

    private var advertisedName: String {
        let trimmed = deviceName.trimmingCharacters(in: .whitespacesAndNewlines)
        return String((trimmed.isEmpty ? Self.computerName() : trimmed).prefix(24))
    }

    /// Opens a five-minute pairing offer and waits for the iPhone to scan it.
    func startPairing() {
        guard !isBusy, !isConnected, pairingTask == nil else { return }
        errorMessage = nil
        let id = UUID(); pairingID = id
        pairingTask = Task { [weak self] in
            await self?.runPairing(id)
            if self?.pairingID == id { self?.pairingTask = nil; self?.pairingID = nil }
        }
    }

    func cancelPairing() {
        pairingTask?.cancel(); pairingTask = nil; pairingID = nil
        pairingLink = nil; pairingExpiresAt = nil
        if !isConnected { status = "Not connected" }
    }

    /// Whether pairing `id` is still the one the person is waiting for.
    private func isCurrent(_ id: UUID) -> Bool { pairingID == id && !Task.isCancelled }

    private func runPairing(_ id: UUID) async {
        do {
            let endpoint = try MobileRelayClient.validatedEndpoint(relayAddress)
            let client = try makeClient(endpoint)
            let offer: MobilePairingStart = try await client.send("POST", "/v1/pairing/start", token: nil,
                body: MobileDesktopLabel(platform: "macOS", name: advertisedName))
            guard isCurrent(id) else { return }
            pairingLink = MobilePairingLink(relay: endpoint, id: offer.id, secret: offer.secret)
            pairingExpiresAt = Date(timeIntervalSince1970: offer.expiresAt)
            status = "Scan the QR code with the CodeRim iPhone app"
            let request = MobilePairingRequest(id: offer.id, secret: offer.secret)
            // MobileRelayClient gives pairing polls their own longer deadline. Retry lost answers;
            // the relay returns the same token until the first snapshot confirms receipt.
            while isCurrent(id), Date().timeIntervalSince1970 < offer.expiresAt {
                let result: MobilePairingPoll
                do { result = try await client.send("POST", "/v1/pairing/poll", token: nil, body: request) }
                catch MobileRelayError.rejected(401) { break }
                catch {
                    if !isCurrent(id) { return }
                    try? await Task.sleep(for: .seconds(3)); continue
                }
                guard let token = result.token, let expiresAt = result.expiresAt else { continue }
                // Cancelled while the answer was on its way: the computer the iPhone added is taken back.
                guard isCurrent(id) else { return await Self.revoke(token, client: client) }
                let saved = MobileCredential(endpoint: endpoint, session: MobileSessionToken(token: token, expiresAt: expiresAt))
                do { try await credentials.save(saved) }
                catch {
                    await Self.revoke(token, client: client)
                    throw error
                }
                // Cancelled while Keychain saved it: nothing is shared, and the saved token goes too.
                guard isCurrent(id) else {
                    if (try? await credentials.load())?.token == token { try? await credentials.delete() }
                    return await Self.revoke(token, client: client)
                }
                defaults.set(true, forKey: "mobileRelayPaired")
                pairingLink = nil; pairingExpiresAt = nil
                try activate(saved)
                return
            }
            guard isCurrent(id) else { return }
            pairingLink = nil; pairingExpiresAt = nil
            status = "The QR code expired. Connect again."
        } catch {
            guard isCurrent(id) else { return }
            pairingLink = nil; pairingExpiresAt = nil
            errorMessage = error.localizedDescription; status = "Connection failed"
        }
    }

    private static func revoke(_ token: String, client: any MobileRelayServing) async {
        let _: MobileOK? = try? await client.send("DELETE", "/v1/session", token: token, body: MobileEmpty())
    }

    private func activate(_ saved: MobileCredential) throws {
        let client = try makeClient(saved.endpoint)
        loop?.cancel(); monitors.values.forEach { $0.stop() }
        self.credential = saved; self.client = client
        generation = UUID(); let run = generation
        serverAddress = saved.endpoint.absoluteString; isConnected = true; status = "Waiting for usage"
        monitors = makeMonitors()
        monitors.values.forEach { $0.start() }
        lastSent = nil
        lastNamed = nil
        loop = Task { [weak self] in
            while !Task.isCancelled {
                await self?.sendDeviceName(generation: run)
                await self?.sendSnapshot(generation: run)
                do { try await Task.sleep(for: .seconds(15)) } catch { break }
            }
        }
    }

    private func sendDeviceName(generation run: UUID?) async {
        guard run == generation, let credential, let client else { return }
        let name = advertisedName
        guard lastNamed != name else { return }
        do {
            let _: MobileOK = try await client.send("PUT", "/v1/device", token: credential.token,
                body: MobileDesktopLabel(platform: "macOS", name: name))
            guard run == generation else { return }
            lastNamed = name
        } catch {
            // The regular connection loop retries, while snapshot sharing can continue.
        }
    }

    private func sendSnapshot(generation run: UUID) async {
        guard run == generation, let credential, let client, let latestSnapshot else { return }
        do {
            let sessions = monitors.mapValues(\.sessions)
            let body = Self.snapshot(latestSnapshot, sessions: sessions, shareTitles: shareTaskTitles)
            // The free relay can afford changes as they happen plus a heartbeat every few minutes.
            guard Self.shouldSend(body, after: lastSent, heartbeat: heartbeat) else { return }
            let reply: MobileSnapshotReply = try await client.send("POST", "/v1/snapshot", token: credential.token, body: body)
            guard run == generation, !Task.isCancelled else { return }
            lastSent = (body, Date()); heartbeat = max(60, min(3600, reply.interval ?? 300))
            serverNotice = reply.notice
            lastSentAt = Date(); status = "Sharing with iPhone"; errorMessage = nil
        } catch {
            guard run == generation, !Task.isCancelled else { return }
            status = "Connection interrupted"; errorMessage = error.localizedDescription
            if case MobileRelayError.rejected(401) = error { stopLocal(); status = "Reconnect iPhone" }
            if case MobileRelayError.expired = error { stopLocal(); status = "Reconnect iPhone" }
        }
    }

    func disconnect() async {
        guard !isBusy else { return }
        isBusy = true; defer { isBusy = false }
        let old = credential, oldClient = client
        stopLocal(); errorMessage = nil
        // Stop local collection first, even if the server is temporarily unreachable.
        do {
            try await credentials.delete()
            defaults.set(false, forKey: "mobileRelayPaired")
            if let old, let oldClient {
                let _: MobileOK = try await oldClient.send("DELETE", "/v1/session", token: old.token, body: MobileEmpty())
            }
            status = "Not connected"
        } catch {
            defaults.set(false, forKey: "mobileRelayPaired")
            status = "Sharing stopped on this Mac"
            errorMessage = "The server could not confirm disconnection. Remove the connection in iPhone Settings when online."
        }
    }

    private static func localMonitors() -> [String: any AgentActivityMonitor] {
        let home = UsageProvider.claudeConfigRoot(home: URL(fileURLWithPath: NSHomeDirectory()))
        return ["codex": CodexActivityMonitor(), "claude": ClaudeSessionMonitor(
            directory: home.appendingPathComponent("sessions"), projects: home.appendingPathComponent("projects"))]
    }

    private func stopLocal() {
        generation = UUID(); loop?.cancel(); loop = nil
        monitors.values.forEach { $0.stop() }; monitors = [:]
        credential = nil; client = nil; isConnected = false; lastSentAt = nil; lastSent = nil; serverNotice = nil
        lastNamed = nil
    }

    static func shouldSend(_ body: MobileSnapshot, after last: (body: MobileSnapshot, at: Date)?,
                           heartbeat: TimeInterval, now: Date = Date()) -> Bool {
        guard let last else { return true }
        if now.timeIntervalSince(last.at) >= heartbeat { return true }
        #if CODERIM_RUST_ACCOUNTING
        // Both original encoders see the current generation time, including if it cannot be encoded.
        guard body.generatedAt.isFinite else { return false }
        if let changed = reportChanged(last.body, body) { return changed }
        #endif
        var previous = last.body; previous.generatedAt = body.generatedAt
        // Sorted keys: the encoder's key order is not otherwise stable between calls.
        let encoder = JSONEncoder(); encoder.outputFormatting = .sortedKeys
        return (try? encoder.encode(previous)) != (try? encoder.encode(body))
    }

    #if CODERIM_RUST_ACCOUNTING
    private static func reportChanged(_ previous: MobileSnapshot, _ next: MobileSnapshot) -> Bool? {
        guard previous.providers.count == next.providers.count, previous.sessions.count == next.sessions.count,
              next.providers.count <= 100, next.sessions.count <= 64 else { return nil }
        // A provider has one timestamp and at most two windows with two optional numbers each.
        let capacity = next.providers.count * 5 + next.sessions.count
        return withUnsafeTemporaryAllocation(of: CRMobileReportNumberPair.self, capacity: capacity) { pairs in
            var count = 0
            var equal = previous.schemaVersion == next.schemaVersion
            func bits(_ number: Double?) -> UInt64 {
                guard let number else { return .max }
                return number.isFinite ? number.bitPattern : Double.infinity.bitPattern
            }
            func append(_ before: Double?, _ after: Double?) {
                pairs[count] = CRMobileReportNumberPair(before: bits(before), after: bits(after))
                count += 1
            }
            // Foundation writes the original scalar sequence, including canonically equivalent spellings.
            func same(_ a: String, _ b: String) -> Bool { a.utf8.elementsEqual(b.utf8) }
            for (before, after) in zip(previous.providers, next.providers) {
                guard before.windows.count == after.windows.count, after.windows.count <= 2 else { return nil }
                equal = equal && before.todayTokens == after.todayTokens && same(before.id, after.id)
                    && same(before.name, after.name) && same(before.state, after.state)
                    && same(before.localState, after.localState)
                append(before.updatedAt, after.updatedAt)
                for (a, b) in zip(before.windows, after.windows) {
                    equal = equal && same(a.name, b.name)
                    append(a.remainingPercent, b.remainingPercent)
                    append(a.resetsAt, b.resetsAt)
                }
            }
            for (before, after) in zip(previous.sessions, next.sessions) {
                equal = equal && before.phase == after.phase && same(before.providerID, after.providerID)
                    && same(before.title, after.title)
                append(before.since, after.since)
            }
            switch cr_mobile_report_changed(pairs.baseAddress, count, equal) {
            case 0: return false
            case 1: return true
            default: return nil
            }
        }
    }
    #endif

    static func snapshot(_ snapshot: CompanionSnapshot, sessions: [String: [AgentSession]], shareTitles: Bool,
                         now: Date = Date()) -> MobileSnapshot {
        #if CODERIM_RUST_ACCOUNTING
        let calendar = Calendar.current
        let providers = Array(snapshot.providers.lazy.filter(\.enabled).prefix(100).map {
            mobileProvider($0, now: now, calendar: calendar)
        })
        #else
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
        #endif
        let selected = Set(providers.map(\.id))
        let groups = sessions.filter { selected.contains($0.key) }
        func reading(_ provider: String, _ session: AgentSession) -> MobileSession {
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
        #if CODERIM_RUST_ACCOUNTING
        if let ranked = rankedSessions(in: groups, reading: reading) {
            return MobileSnapshot(generatedAt: now.timeIntervalSince1970, providers: providers, sessions: ranked)
        }
        #endif
        let active = groups.flatMap { provider, values in
            values.map { reading(provider, $0) }
        }.sorted { a, b in
            let rank: [MobileSession.Phase: Int] = [.waiting: 0, .working: 1, .idle: 2, .unavailable: 3]
            if rank[a.phase] != rank[b.phase] { return rank[a.phase, default: 3] < rank[b.phase, default: 3] }
            return (a.since ?? 0) > (b.since ?? 0)
        }
        return MobileSnapshot(generatedAt: now.timeIntervalSince1970, providers: providers, sessions: Array(active.prefix(64)))
    }

    #if CODERIM_RUST_ACCOUNTING
    private struct ReportWindows {
        let values: [CompanionLimitWindow]
        let headline: String?
    }

    private static func mobileProvider(_ provider: CompanionProvider, now: Date, calendar: Calendar) -> MobileProvider {
        let limits = provider.limits, usage = provider.localUsage
        let ageLocal = usage?.state == .ready || usage?.state == .partial
        let reading = CRMobileProviderReading(
            local_updated: usage?.updatedAt?.timeIntervalSinceReferenceDate ?? 0,
            limits_updated: limits.updatedAt?.timeIntervalSinceReferenceDate ?? 0,
            limit_age: limits.staleAfterSeconds,
            today: usage?.totals[CompanionPeriod.today.rawValue]?.totalTokens ?? -1,
            age_local: ageLocal, has_local_date: usage?.updatedAt != nil,
            age_limits: limits.state == .ready || limits.state == .partial,
            partial_limits: limits.state == .partial, has_limit_date: limits.updatedAt != nil)
        let windows = ReportWindows(values: limits.windows, headline: limits.headlineID ?? limits.windows.first?.id)
        let projection = withUnsafePointer(to: windows) { context in
            cr_mac_mobile_provider(reading, now.timeIntervalSinceReferenceDate, limits.windows.count, context) { context, index in
                let source = context!.assumingMemoryBound(to: ReportWindows.self)
                let row = source.pointee.values[index]
                return CRMobileReportWindow(reset: row.resetsAt?.timeIntervalSinceReferenceDate ?? .nan,
                                            used: row.usedPercent ?? .nan,
                                            matches_headline: row.id == source.pointee.headline)
            }
        }
        var shown: [MobileUsageWindow] = []
        func appendWindow(_ index: Int, remaining: Double) {
            guard index >= 0 else { return }
            let entry = limits.windows[index]
            shown.append(MobileUsageWindow(name: String(entry.name.prefix(32)),
                remainingPercent: remaining.isNaN ? nil : remaining, resetsAt: entry.resetsAt?.timeIntervalSince1970))
        }
        appendWindow(projection.first, remaining: projection.first_remaining)
        appendWindow(projection.second, remaining: projection.second_remaining)
        var localState = usage?.state ?? .unavailable
        if let usage, ageLocal, projection.stale_local
            || !calendar.isDate(usage.periodsAsOf, inSameDayAs: now)
            || usage.timeZoneIdentifier != calendar.timeZone.identifier {
            localState = .stale
        }
        return MobileProvider(id: provider.id, name: String(provider.name.prefix(32)),
            state: (projection.stale_limits ? CompanionState.stale : limits.state).rawValue,
            windows: shown, todayTokens: projection.today < 0 ? nil : projection.today,
            localState: localState.rawValue, updatedAt: limits.updatedAt?.timeIntervalSince1970)
    }

    /// Keep private fields on this Mac. Convert only the selected rows to the mobile wire format.
    private static func rankedSessions(in groups: [String: [AgentSession]],
                                       reading: (String, AgentSession) -> MobileSession) -> [MobileSession]? {
        let count = groups.values.reduce(0) { $0 + $1.count }
        guard count > 0 else { return [] }
        guard count <= 1_000_000 else { return nil }
        var keys: [CRMobileSessionKey] = []
        keys.reserveCapacity(count)
        var ranges: [(provider: String, rows: [AgentSession], start: Int)] = []
        for (provider, rows) in groups where !rows.isEmpty {
            ranges.append((provider, rows, keys.count))
            for row in rows {
                let rank: UInt32 = switch row.state {
                case .waiting: 0
                case .busy: 1
                case .idle: 2
                case .unavailable: 3
                }
                let since = row.since == .distantPast ? 0 : row.since.timeIntervalSince1970
                keys.append(CRMobileSessionKey(since: since, rank: rank, reserved: 0))
            }
        }
        let capacity = min(count, 64)
        var indices = [UInt32](repeating: 0, count: capacity)
        let written = cr_mobile_session_order(keys, UInt32(count), &indices, UInt32(capacity))
        guard written == UInt32(capacity) else { return nil }
        var result: [MobileSession] = []
        result.reserveCapacity(capacity)
        for index in indices {
            let i = Int(index)
            guard i < count, let group = ranges.last(where: { $0.start <= i }) else { return nil }
            result.append(reading(group.provider, group.rows[i - group.start]))
        }
        return result
    }
    #endif
}
