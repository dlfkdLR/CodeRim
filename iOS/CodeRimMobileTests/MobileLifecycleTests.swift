import XCTest
@testable import CodeRimMobile

private actor MemoryCredentials: MobileCredentialStoring {
    var value: MobileCredential?
    private let delay: Duration
    private let beforeDelete: (@Sendable () async -> Void)?
    init(_ value: MobileCredential?, delay: Duration = .zero, beforeDelete: (@Sendable () async -> Void)? = nil) {
        self.value = value; self.delay = delay; self.beforeDelete = beforeDelete
    }
    func load() async throws -> MobileCredential? { try await Task.sleep(for: delay); return value }
    func save(_ credential: MobileCredential) { value = credential }
    func delete() async { await beforeDelete?(); value = nil }
    func delete(matching expected: MobileCredential) async {
        await beforeDelete?()
        if value == expected { value = nil }
    }
}
private actor OfflineLogoutRelay: MobileRelayServing {
    nonisolated let endpoint = URL(string: "https://relay.example.com")!
    private(set) var calls: [String] = []
    func get<Response: Decodable & Sendable>(_ path: String, token: String) throws -> Response {
        calls.append("GET \(path)")
        let data = Data(#"{"state":{"connection":"offline","updatedAt":1790000000,"staleAt":0,"providers":[],"sessions":[],"additionalSessionCount":0,"workingCount":0,"waitingCount":0,"unavailableCount":0},"preferences":{"providerIDs":["codex","claude"]},"availableProviders":[{"id":"codex","name":"Codex"},{"id":"gemini","name":"Gemini"}]}"#.utf8)
        return try JSONDecoder().decode(Response.self, from: data)
    }
    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(_ method: String, _ path: String, token: String?, body: Body) throws -> Response {
        calls.append("\(method) \(path)")
        throw URLError(.notConnectedToInternet)
    }
}

private actor FlakyRelay: MobileRelayServing {
    nonisolated let endpoint = URL(string: "https://relay.example.com")!
    var failure: Error?
    func setFailure(_ error: Error?) { failure = error }
    func get<Response: Decodable & Sendable>(_ path: String, token: String) throws -> Response {
        if let failure { throw failure }
        let data = Data(#"{"state":{"connection":"connected","updatedAt":1790000000,"staleAt":1790000600,"providers":[],"sessions":[],"additionalSessionCount":0,"workingCount":0,"waitingCount":0,"unavailableCount":0},"preferences":{"providerIDs":["codex"]},"availableProviders":[{"id":"codex","name":"Codex"}]}"#.utf8)
        return try JSONDecoder().decode(Response.self, from: data)
    }
    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(_ method: String, _ path: String, token: String?, body: Body) throws -> Response {
        throw URLError(.notConnectedToInternet)
    }
}

@MainActor
final class MobileLifecycleTests: XCTestCase {
    #if DEBUG
    func testSettingsFixtureRejectsAnOlderSnapshotAfterSavingProviders() async throws {
        let relay = DebugSettingsRelay(empty: false, noServices: false)
        func snapshot() async throws -> MobileSnapshotResponse {
            try await relay.get("/v1/snapshot", token: "fixture")
        }
        func save(_ ids: [String]) async throws {
            let response: MobileOK = try await relay.send("PUT", "/v1/preferences", token: "fixture",
                                                          body: MobilePreferences(providerIDs: ids))
            XCTAssertTrue(response.ok)
        }

        let original = try await snapshot()
        try await save(["claude"])
        let saved = try await snapshot()
        XCTAssertEqual(saved.preferences.providerIDs, ["claude"])
        XCTAssertGreaterThan(try XCTUnwrap(saved.state.viewRevision), try XCTUnwrap(original.state.viewRevision))
        XCTAssertFalse(original.state.supersedes(saved.state))

        let staleChoice = MobileNavigation(axis: "device-select", direction: 1,
                                           expectedRevision: original.state.viewRevision, deviceID: "pc")
        let unchanged: MobileSnapshotResponse = try await relay.send("POST", "/v1/view", token: "fixture", body: staleChoice)
        XCTAssertEqual(unchanged.state.focus?.deviceID, original.state.focus?.deviceID)
        try await save(["claude"])
        let repeated = try await snapshot()
        XCTAssertGreaterThan(try XCTUnwrap(repeated.state.viewRevision), try XCTUnwrap(saved.state.viewRevision))
        do {
            try await save(["claude", "claude"])
            XCTFail("The relay should reject duplicate provider IDs")
        } catch MobileRelayError.rejected(400) {}
        let afterFailure = try await snapshot()
        XCTAssertEqual(afterFailure.preferences.providerIDs, ["claude"])
        XCTAssertEqual(afterFailure.state.viewRevision, repeated.state.viewRevision)
    }
    #endif


    func testActivityFollowsAPositiveTotalAcrossIntegerBounds() {
        let cases: [(Int, Int, Bool)] = [
            (0, 0, false), (1, 0, true), (0, 1, true),
            (-2, 1, false), (-1, 2, true), (1, -1, false),
            (.max, .min, false), (.max, 1, true), (1, .max, true),
            (.min, -1, false), (-1, .min, false), (.max, .max, true), (.min, .min, false),
        ]
        for (working, waiting, expectedStart) in cases {
            var following = MobileActivityFollowing()
            let action = following.observe(working: working, waiting: waiting, serverPush: false,
                                           active: false, busy: false, authorized: { true })
            XCTAssertEqual(action, expectedStart ? .start : .none, "working=\(working), waiting=\(waiting)")
        }
    }

    #if CODERIM_RUST_MOBILE_SELECTION
    func testActivityRegistrationReportsEveryRetryAndStopsAfterSixAttempts() async {
        var delays: [Int] = [], reports: [String] = [], attempts = 0
        await MobilePushRegistration.run(activity: true, sameLogin: { true }, relayPush: { true },
                                         report: { reports.append($0) }, sleep: { delays.append($0) }) {
            attempts += 1
            throw URLError(.timedOut)
        }
        XCTAssertEqual(attempts, 6)
        XCTAssertEqual(delays, [2, 5, 15, 30, 60])
        XCTAssertEqual(reports, Array(repeating: "Retrying push connection", count: 6) + ["Push connection failed · Start again"])

        var current = true, starterAttempts = 0
        await MobilePushRegistration.run(activity: false, sameLogin: { current }, report: { _ in XCTFail() },
                                         sleep: { delay in XCTAssertEqual(delay, 5); current = false }) {
            starterAttempts += 1
            throw URLError(.timedOut)
        }
        XCTAssertEqual(starterAttempts, 1)
    }
    #endif


    func testSnapshotsCheckPushBeforeRejectingAndRetryAnOlderIslandOnlyOnce() {
        func version(_ revision: Int?, _ data: Double?, _ evaluated: Double?, _ stale: Double) -> MobileActivityState {
            var s = MobileActivityState.disconnected
            s.viewRevision = revision
            s.dataVersion = data
            s.evaluatedAt = evaluated
            s.staleAt = stale
            return s
        }
        let incoming = version(1, 3, 8, 90)
        let laterDashboard = version(2, nil, nil, 10)
        let header = incoming.refreshHeader(over: laterDashboard, previousPush: false, nextPush: true)
        XCTAssertTrue(header.registerPush)
        XCTAssertFalse(header.checkActivities)
        let newer = version(1, 3, 9, 60)
        XCTAssertEqual(incoming.resolveSnapshot(against: [newer], mayRetry: true, stateFor: { $0 }), .retry)
        XCTAssertEqual(incoming.resolveSnapshot(against: [newer], mayRetry: false, stateFor: { $0 }), .keep)
        XCTAssertEqual(incoming.resolveSnapshot(against: [incoming, incoming], mayRetry: false, stateFor: { $0 }), .accept)
        XCTAssertEqual(incoming.resolveSnapshot(against: [MobileActivityState](), mayRetry: true, stateFor: { $0 }), .accept)
        // A legacy entry has no evaluatedAt. Comparison then uses staleAt and retains array order.
        let olderRelay = version(1, 3, nil, 95)
        XCTAssertEqual(incoming.resolveSnapshot(against: [olderRelay, newer], mayRetry: false, stateFor: { $0 }), .keep)
    }

    func testForegroundFollowingRespectsManualStopAndTimesOnlyLocallyStartedActivities() {
        var following = MobileActivityFollowing()
        var permissions = 0, clockReads = 0
        var time = 10.0
        func refresh(_ work: Bool, _ active: Bool, push: Bool = false, authorized: Bool = true) -> MobileActivityFollowing.Action {
            following.observe(working: work ? 1 : 0, waiting: 0, serverPush: push, active: active, busy: false, authorized: {
                permissions += 1
                return authorized
            }, now: {
                clockReads += 1
                return Date(timeIntervalSinceReferenceDate: time)
            })
        }
        XCTAssertEqual(refresh(true, false, push: true), .none)
        XCTAssertEqual(permissions, 0)
        XCTAssertEqual(refresh(true, false, authorized: false), .none)
        XCTAssertFalse(following.autoStarted)
        XCTAssertEqual(refresh(true, false), .start)
        following.stopByUser()
        XCTAssertEqual(refresh(true, false), .none)
        XCTAssertEqual(permissions, 2)
        following.didResume()
        XCTAssertEqual(refresh(true, false), .start)
        XCTAssertEqual(refresh(false, true), .none)
        XCTAssertEqual(clockReads, 2)
        time = 129.999
        XCTAssertEqual(refresh(false, true), .none)
        time = 130
        XCTAssertEqual(refresh(false, true), .stop)
        XCTAssertNil(following.idleSince)
        XCTAssertFalse(following.autoStarted)
        XCTAssertEqual(refresh(false, true), .none)
        XCTAssertEqual(clockReads, 4)
    }

    func testAnOfflineNoticeClearsWhenTheRelayAnswersAgain() async throws {
        let relay = FlakyRelay()
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        XCTAssertNil(model.errorMessage)

        await relay.setFailure(URLError(.notConnectedToInternet))
        await model.refresh()
        XCTAssertEqual(model.errorMessage, "You're offline. Showing the last update from your computer.")
        XCTAssertTrue(model.signedIn)

        await relay.setFailure(URLError(.timedOut))
        await model.refresh()
        XCTAssertEqual(model.errorMessage, "Can't reach the CodeRim relay right now. It will try again.")

        await relay.setFailure(nil)
        await model.refresh()
        XCTAssertNil(model.errorMessage)
    }

    /// Polling clears only its own notice; another action may still need attention.
    func testARefreshDoesNotHideAnotherActionsError() async throws {
        let relay = FlakyRelay()
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        await model.selectProvider("codex", enabled: false)
        XCTAssertEqual(model.errorMessage, "Select at least one provider to display.")
        await model.refresh()
        XCTAssertEqual(model.errorMessage, "Select at least one provider to display.")
    }

    private func credential(expiresAt: Double = Date().addingTimeInterval(600).timeIntervalSince1970) -> MobileCredential {
        .init(endpoint: URL(string: "https://relay.example.com")!,
              session: .init(token: "synthetic-test-token", expiresAt: expiresAt))
    }
    /// The relay renews tokens in use: only its 401, not the original saved expiry, signs the phone out.
    func testThePastSavedExpiryDoesNotSignOutButARelay401Does() async throws {
        let renewed = MemoryCredentials(credential(expiresAt: 1))
        let accepted = MobileAppModel(credentials: renewed, makeClient: { _ in StatusRelay(status: 200) })
        await accepted.restore()
        XCTAssertTrue(accepted.signedIn)
        let kept = try await renewed.load(); XCTAssertNotNil(kept)

        let ended = MemoryCredentials(credential(expiresAt: 1))
        let model = MobileAppModel(credentials: ended, makeClient: { _ in StatusRelay(status: 401) })
        await model.restore()
        XCTAssertFalse(model.signedIn)
        let stored = try await ended.load(); XCTAssertNil(stored)
        XCTAssertFalse(model.activityActive)
    }
    func testExternalPairingURLsNeverCreateAccountsClaimOrReplaceStoredCredentials() async throws {
        let saved = credential(), storage = MemoryCredentials(nil), relay = OfflineLogoutRelay()
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        let urls = ["coderim://pair?r=https://relay.example.com&i=" + String(repeating: "i", count: 43) + "&s=" + String(repeating: "s", count: 43),
                    "coderim://pair?r=https://other.example.com&i=" + String(repeating: "i", count: 43) + "&s=" + String(repeating: "s", count: 43)]
        // Cold launch and already restored sessions must both ignore unsolicited enrollment.
        for url in urls { model.handleExternalURL(try XCTUnwrap(URL(string: url))) }
        var calls = await relay.calls; XCTAssertTrue(calls.isEmpty)
        XCTAssertFalse(model.signedIn)
        await storage.save(saved)
        await model.restore()
        let before = await relay.calls
        for url in urls { model.handleExternalURL(try XCTUnwrap(URL(string: url))) }
        calls = await relay.calls; XCTAssertEqual(calls, before)
        let retained = try await storage.load()
        XCTAssertEqual(retained?.token, saved.token)
        XCTAssertEqual(retained?.endpoint, saved.endpoint)
        XCTAssertTrue(model.signedIn)
        XCTAssertEqual(model.dashboardRequest, 0)
        model.handleExternalURL(try XCTUnwrap(URL(string: "coderim://dashboard")))
        XCTAssertEqual(model.dashboardRequest, 1)
    }

    func testRestoreLocksLoginUntilAsynchronousCredentialLookupCompletes() async throws {
        let storage = MemoryCredentials(nil, delay: .milliseconds(150)), relay = OfflineLogoutRelay()
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        let restore = Task { await model.restore() }
        await Task.yield()
        XCTAssertTrue(model.busy)
        await restore.value
        XCTAssertFalse(model.busy)
    }
    /// A QR code scanned with the Camera opens the app: the launch task and the link both restore. The link
    /// waits for the saved connection and joins with it, instead of being dropped as "busy".
    func testAQRLinkThatOpensTheAppWaitsForTheRestoreAndIsNotDropped() async throws {
        let storage = MemoryCredentials(credential(), delay: .milliseconds(150)), relay = PairingRelay()
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        let launch = Task { await model.restore() }
        await Task.yield()
        await model.connect(link)
        await launch.value
        let calls = await relay.calls
        XCTAssertTrue(calls.contains("POST /v1/pairing/claim"), "\(calls)")
        XCTAssertFalse(calls.contains("POST /v1/accounts"), "joined with the restored account")
        XCTAssertNil(model.errorMessage)
    }
    func testOfflineLogoutClearsCredentialAndLiveActivityLocally() async throws {
        let storage = MemoryCredentials(credential()), relay = OfflineLogoutRelay()
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore(); XCTAssertTrue(model.signedIn)
        await model.signOut()
        XCTAssertFalse(model.signedIn)
        XCTAssertFalse(model.activityActive)
        let stored = try await storage.load(); XCTAssertNil(stored)
        XCTAssertNotNil(model.errorMessage)
    }
    func testAccountDeletionDoesNotClaimSuccessWhenServerIsOffline() async throws {
        let storage = MemoryCredentials(credential()), relay = OfflineLogoutRelay()
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore()
        await model.signOut(deleteAccount: true)
        XCTAssertTrue(model.signedIn)
        let stored = try await storage.load(); XCTAssertNotNil(stored)
        XCTAssertNotNil(model.errorMessage)
    }
    func testSelectedButUnavailableProviderCanStillBeDeselected() async throws {
        let storage = MemoryCredentials(credential()), relay = OfflineLogoutRelay()
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore()
        XCTAssertEqual(Set(model.selectionOptions.map(\.id)), ["codex", "claude", "gemini"])
        XCTAssertEqual(model.preferences.providerIDs, ["codex", "claude"])
    }
}

private actor ReorderedRelay: MobileRelayServing {
    nonisolated let endpoint = URL(string: "https://relay.example.com")!
    private var count = 0
    func get<Response: Decodable & Sendable>(_ path: String, token: String) async throws -> Response {
        let revision = count; count += 1
        if revision == 1 { try await Task.sleep(for: .milliseconds(120)) }
        let state = MobileActivityState(viewRevision: revision, connection: "offline", updatedAt: 0, staleAt: 0,
            providers: [], sessions: [], additionalSessionCount: 0, workingCount: 0, waitingCount: 0, unavailableCount: 0)
        let response = MobileSnapshotResponse(state: state, preferences: MobilePreferences(), availableProviders: [])
        return try JSONDecoder().decode(Response.self, from: JSONEncoder().encode(response))
    }
    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(_ method: String, _ path: String, token: String?, body: Body) throws -> Response {
        throw URLError(.notConnectedToInternet)
    }
}
extension MobileLifecycleTests {
    func testLateRefreshCannotRevertNewerProviderPage() async throws {
        let storage = MemoryCredentials(credential()), relay = ReorderedRelay()
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore()
        let oldRequest = Task { await model.refresh() }
        try await Task.sleep(for: .milliseconds(20))
        await model.refresh(); await oldRequest.value
        XCTAssertEqual(model.state.viewRevision, 2)
    }
}

private actor StatusRelay: MobileRelayServing {
    nonisolated let endpoint = URL(string: "https://relay.example.com")!
    let status: Int
    init(status: Int) { self.status = status }
    func get<Response: Decodable & Sendable>(_ path: String, token: String) async throws -> Response {
        guard status == 200 else { throw MobileRelayError.rejected(status) }
        let state = MobileActivityState(viewRevision: 0, connection: "offline", updatedAt: 0, staleAt: 0,
            providers: [], sessions: [], additionalSessionCount: 0, workingCount: 0, waitingCount: 0, unavailableCount: 0)
        let response = MobileSnapshotResponse(state: state, preferences: MobilePreferences(), availableProviders: [])
        return try JSONDecoder().decode(Response.self, from: JSONEncoder().encode(response))
    }
    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(_ method: String, _ path: String, token: String?, body: Body) throws -> Response {
        throw URLError(.notConnectedToInternet)
    }
}

/// Same view revision, different content times: the answer to the older request arrives last.
private actor SameRevisionRelay: MobileRelayServing {
    nonisolated let endpoint = URL(string: "https://relay.example.com")!
    private var count = 0
    func get<Response: Decodable & Sendable>(_ path: String, token: String) async throws -> Response {
        let call = count; count += 1
        let dataVersion: Double = call == 1 ? 100 : call == 2 ? 200 : 50
        if call == 1 { try await Task.sleep(for: .milliseconds(120)) }
        let state = MobileActivityState(viewRevision: 3, dataVersion: dataVersion, connection: "offline", updatedAt: dataVersion, staleAt: 0,
            providers: [], sessions: [], additionalSessionCount: 0, workingCount: 0, waitingCount: 0, unavailableCount: 0)
        let response = MobileSnapshotResponse(state: state, preferences: MobilePreferences(), availableProviders: [])
        return try JSONDecoder().decode(Response.self, from: JSONEncoder().encode(response))
    }
    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(_ method: String, _ path: String, token: String?, body: Body) throws -> Response {
        throw URLError(.notConnectedToInternet)
    }
}
extension MobileLifecycleTests {
    func testLateAnswerWithTheSameRevisionCannotReplaceNewerData() async throws {
        let storage = MemoryCredentials(credential()), relay = SameRevisionRelay()
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore()
        let oldRequest = Task { await model.refresh() }
        try await Task.sleep(for: .milliseconds(20))
        await model.refresh(); await oldRequest.value
        XCTAssertEqual(model.state.dataVersion, 200)
    }

    func testRevisionOrdersScreensAndDataVersionOrdersContent() {
        func state(_ revision: Int?, _ data: Double?) -> MobileActivityState {
            MobileActivityState(viewRevision: revision, dataVersion: data, connection: "connected", updatedAt: 0, staleAt: 0,
                providers: [], sessions: [], additionalSessionCount: 0, workingCount: 0, waitingCount: 0, unavailableCount: 0)
        }
        XCTAssertTrue(state(2, 1).supersedes(state(1, 99)), "a later screen wins even with older content")
        XCTAssertFalse(state(1, 99).supersedes(state(2, 1)))
        XCTAssertTrue(state(2, 5).supersedes(state(2, 5)))
        XCTAssertFalse(state(2, 4).supersedes(state(2, 5)))
        XCTAssertTrue(state(nil, nil).supersedes(state(0, nil)), "answers from an older relay still apply")
    }

    /// A heartbeat with unchanged content brings a computer back without a new content version. The
    /// "offline" answer from before it must not replace the "connected" answer from after it.
    func testALateOfflineAnswerCannotUndoAHeartbeat() {
        func state(_ connection: String, staleAt: Double) -> MobileActivityState {
            MobileActivityState(viewRevision: 0, dataVersion: 1, connection: connection, updatedAt: 0, staleAt: staleAt,
                providers: [], sessions: [], additionalSessionCount: 0, workingCount: 0, waitingCount: 0, unavailableCount: 0)
        }
        let before = state("offline", staleAt: 1_000), after = state("connected", staleAt: 1_700)
        XCTAssertTrue(after.supersedes(before))
        XCTAssertFalse(before.supersedes(after))
    }

    /// A limit that reset between two answers changes neither the content version nor the last contact.
    /// The answer evaluated later wins, so "needs a refresh" is not undone by spent numbers.
    func testALateAnswerFromBeforeALimitResetCannotRestoreIt() {
        func state(_ providerState: String, evaluatedAt: Double?) -> MobileActivityState {
            let provider = MobileProvider(id: "codex", name: "Codex", state: providerState, windows: [], todayTokens: nil, localState: "ready", updatedAt: 0)
            return MobileActivityState(viewRevision: 0, dataVersion: 1, evaluatedAt: evaluatedAt, connection: "connected", updatedAt: 0, staleAt: 1_660,
                providers: [provider], sessions: [], additionalSessionCount: 0, workingCount: 0, waitingCount: 0, unavailableCount: 0)
        }
        let ready = state("ready", evaluatedAt: 1_299), stale = state("stale", evaluatedAt: 1_301)
        XCTAssertTrue(stale.supersedes(ready))
        XCTAssertFalse(ready.supersedes(stale))
        XCTAssertTrue(state("ready", evaluatedAt: nil).supersedes(stale), "an older relay falls back to last contact")
    }
}

private actor ProviderChoiceRelay: MobileRelayServing {
    nonisolated let endpoint = URL(string: "https://relay.example.com")!
    enum ResultMode: Sendable { case success, failure, conflict }
    let mode: ResultMode
    let conflictID: String
    var selected = "codex"
    var revision = 0
    private(set) var request: MobileNavigation?
    private var deviceID: String
    private let replyDeviceID: String?
    init(_ mode: ResultMode, conflictID: String = "codex", deviceID: String = "mac", replyDeviceID: String? = nil) {
        self.mode = mode; self.conflictID = conflictID
        self.deviceID = deviceID; self.replyDeviceID = replyDeviceID
    }
    func get<Response: Decodable & Sendable>(_ path: String, token: String) throws -> Response {
        let options = [MobileProviderOption(id: "codex", name: "Codex"), .init(id: "claude", name: "Claude")]
        let provider = MobileProvider(id: selected, name: selected == "codex" ? "Codex" : "Claude", state: "unavailable", windows: [], todayTokens: nil, localState: "unavailable", updatedAt: nil)
        let state = MobileActivityState(focus: .init(deviceID: deviceID, deviceName: "Mac", platform: "macOS", deviceIndex: 1, deviceCount: 1, providerIndex: selected == "codex" ? 1 : 2, providerCount: 2), viewRevision: revision, connection: "offline", updatedAt: 0, staleAt: 0, providers: [provider], sessions: [], additionalSessionCount: 0, workingCount: 0, waitingCount: 0, unavailableCount: 0)
        let response = MobileSnapshotResponse(state: state, preferences: MobilePreferences(), availableProviders: options, displayProviders: options)
        return try JSONDecoder().decode(Response.self, from: JSONEncoder().encode(response))
    }
    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(_ method: String, _ path: String, token: String?, body: Body) throws -> Response {
        request = try JSONDecoder().decode(MobileNavigation.self, from: JSONEncoder().encode(body))
        if mode == .failure { throw URLError(.notConnectedToInternet) }
        revision += 1
        if mode == .success { selected = request?.providerID ?? selected }
        if mode == .conflict { selected = conflictID }
        if let replyDeviceID { deviceID = replyDeviceID }
        return try get("/v1/snapshot", token: token ?? "")
    }
}
extension MobileLifecycleTests {
    func testExplicitChoiceIsRememberedAndBoundToDisplayedDeviceAndRevision() async throws {
        let relay = ProviderChoiceRelay(.success)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        let changed = await model.showProvider("claude")
        XCTAssertTrue(changed); XCTAssertEqual(model.state.providers.first?.id, "claude")
        let request = await relay.request
        XCTAssertEqual(request?.deviceID, "mac"); XCTAssertEqual(request?.expectedRevision, 0)
        await model.refresh()
        XCTAssertEqual(model.state.providers.first?.id, "claude")
        XCTAssertEqual(model.displayProviders.map(\.id), ["codex", "claude"])
    }
    func testFailedChoiceKeepsExistingServiceAndReportsError() async throws {
        let relay = ProviderChoiceRelay(.failure)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        let changed = await model.showProvider("claude")
        XCTAssertFalse(changed); XCTAssertEqual(model.state.providers.first?.id, "codex")
        XCTAssertNotNil(model.errorMessage); XCTAssertFalse(model.busy)
    }
    func testConflictingChoiceDoesNotDismissAsSuccess() async throws {
        let relay = ProviderChoiceRelay(.conflict)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        let changed = await model.showProvider("claude")
        XCTAssertFalse(changed); XCTAssertEqual(model.state.viewRevision, 1)
        XCTAssertEqual(model.state.providers.first?.id, "codex"); XCTAssertNotNil(model.errorMessage)
    }
    func testProviderChoiceRequiresTheSameRelayDeviceBytesAfterAConflict() async throws {
        let original = "é", replacement = "e\u{301}"
        let relay = ProviderChoiceRelay(.conflict, conflictID: "claude", deviceID: original, replyDeviceID: replacement)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()

        let changed = await model.showProvider("claude")
        let request = await relay.request
        XCTAssertEqual(request?.deviceID.map { Array($0.utf8) }, Array(original.utf8))
        XCTAssertEqual(request?.expectedRevision, 0)
        XCTAssertFalse(changed)
        XCTAssertNotNil(model.errorMessage)
        XCTAssertFalse(model.busy)
        XCTAssertEqual(model.state.viewRevision, 1)
        XCTAssertEqual(model.state.focus.map { Array($0.deviceID.utf8) }, Array(replacement.utf8))
        XCTAssertEqual(model.state.providers.first?.id, "claude")
    }

    func testRechoosingCheckedServiceStillValidatesNewerIslandFocus() async throws {
        let relay = ProviderChoiceRelay(.conflict, conflictID: "claude")
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        XCTAssertEqual(model.state.providers.first?.id, "codex")
        let changed = await model.showProvider("codex")
        XCTAssertFalse(changed)
        XCTAssertEqual(model.state.providers.first?.id, "claude")
        XCTAssertNotNil(model.errorMessage)
        let request = await relay.request; XCTAssertNotNil(request)
    }
    func testChoiceOutsideCurrentComputerIsNotSent() async throws {
        let relay = ProviderChoiceRelay(.success)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        let changed = await model.showProvider("gemini")
        XCTAssertFalse(changed)
        let request = await relay.request; XCTAssertNil(request)
    }
}

private actor DeviceChoiceRelay: MobileRelayServing {
    nonisolated let endpoint = URL(string: "https://relay.example.com")!
    enum ResultMode: Sendable { case success, failure, conflict, overlapping }
    let mode: ResultMode
    var selected = "mac"
    var revision = 0
    private(set) var request: MobileNavigation?
    let initialIDs: [String]
    let replyIDs: [String]?
    let replyFocus: String?
    init(_ mode: ResultMode, initialIDs: [String]? = nil, replyIDs: [String]? = nil, replyFocus: String? = nil) {
        self.mode = mode
        self.initialIDs = initialIDs ?? [mode == .overlapping ? "pc" : "mac", "pc"]
        self.replyIDs = replyIDs
        self.replyFocus = replyFocus
    }
    func get<Response: Decodable & Sendable>(_ path: String, token: String) throws -> Response {
        let ids = revision > 0 ? replyIDs ?? initialIDs : initialIDs
        let devices: [MobileDevice] = [
            .init(id: ids[0], name: "Personal Mac", platform: "macOS", online: true, lastSeen: 1_790_000_000),
            .init(id: ids[1], name: "Work PC", platform: "windows", online: false, lastSeen: 1_789_999_000)]
        let focus = MobileFocus(deviceID: selected, deviceName: selected == "mac" ? "Personal Mac" : "Work PC",
                                platform: selected == "mac" ? "macOS" : "windows", deviceIndex: selected == "mac" ? 1 : 2,
                                deviceCount: 2, providerIndex: 1, providerCount: 1)
        let provider = MobileProvider(id: "codex", name: "Codex", state: "ready",
                                      windows: [.init(name: "Week", remainingPercent: selected == "mac" ? 75 : 40, resetsAt: nil)],
                                      todayTokens: nil, localState: "ready", updatedAt: nil)
        let state = MobileActivityState(focus: focus, viewRevision: revision, connection: selected == "mac" ? "connected" : "offline",
                                        updatedAt: 0, staleAt: selected == "mac" ? 1_900_000_000 : 0,
                                        providers: [provider], sessions: [], additionalSessionCount: 0,
                                        workingCount: 0, waitingCount: 0, unavailableCount: 0)
        let response = MobileSnapshotResponse(state: state, preferences: MobilePreferences(),
                                              availableProviders: [.init(id: "codex", name: "Codex")], devices: devices)
        return try JSONDecoder().decode(Response.self, from: JSONEncoder().encode(response))
    }
    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(_ method: String, _ path: String, token: String?, body: Body) throws -> Response {
        request = try JSONDecoder().decode(MobileNavigation.self, from: JSONEncoder().encode(body))
        if mode == .failure { throw URLError(.notConnectedToInternet) }
        revision += 1
        if mode == .success { selected = replyFocus ?? request?.deviceID ?? selected }
        return try get("/v1/snapshot", token: token ?? "")
    }
}

extension MobileLifecycleTests {
    func testRelayIDsWithDifferentUnicodeBytesCanSelectSeparateComputers() async throws {
        let ids = ["é", "e\u{301}"]
        let relay = DeviceChoiceRelay(.success, initialIDs: ids)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        let rows = SettingsDeviceItem.rows(model.devices)
        XCTAssertEqual(Set(rows.map(\.id)).count, 2)
        XCTAssertEqual(Set(rows.map { $0.accessibilityID("show-device") }).count, 2)
        XCTAssertFalse(rows.contains(where: \.hasSharedID))
        for id in ids {
            let changed = await model.showDevice(id)
            XCTAssertTrue(changed)
            let request = await relay.request
            XCTAssertEqual(request?.deviceID.map { Array($0.utf8) }, Array(id.utf8))
        }
    }

    func testChoiceStaysOpenWhenReplyBecomesAmbiguousOrFocusHasDifferentBytes() async throws {
        for relay in [DeviceChoiceRelay(.success, initialIDs: ["é", "pc"], replyIDs: ["é", "é"]),
                      DeviceChoiceRelay(.success, initialIDs: ["é", "e\u{301}"], replyFocus: "e\u{301}")] {
            let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
            await model.restore()
            let changed = await model.showDevice("é")
            XCTAssertFalse(changed)
            XCTAssertNotNil(model.errorMessage)
            let request = await relay.request
            XCTAssertNotNil(request)
            XCTAssertEqual(model.state.viewRevision, 1)
        }
    }

    func testAmbiguousChoiceNeverPostsADeviceID() async throws {
        let relay = DeviceChoiceRelay(.overlapping)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        let chosen = await model.showDevice("pc")
        let request = await relay.request
        XCTAssertFalse(chosen)
        XCTAssertNil(request)
    }

    func testRestoredRowsKeepNamedIdentityAcrossReordersAndStatusUpdates() throws {
        let devices = [
            MobileDevice(id: "pc", name: "Office:PC", platform: "windows", online: true, lastSeen: 10),
            MobileDevice(id: "pc", name: "Office:PC", platform: "macOS", online: false, lastSeen: 0),
            MobileDevice(id: "pc", name: "Home", platform: "windows", online: false, lastSeen: 5),
            MobileDevice(id: ".restored.", name: "Other", platform: "macOS", online: true, lastSeen: 5),
        ]
        let rows = SettingsDeviceItem.rows(devices)
        var refreshed = Array(devices.reversed())
        refreshed[1].online.toggle(); refreshed[1].lastSeen += 10
        let reordered = SettingsDeviceItem.rows(refreshed)
        XCTAssertEqual(rows.map(\.id), reordered.reversed().map(\.id))
        XCTAssertEqual(rows.map { $0.accessibilityID("show-device") }, reordered.reversed().map { $0.accessibilityID("show-device") })
        XCTAssertEqual(rows.map(\.hasSharedID), [true, true, true, false])
        let twins = SettingsDeviceItem.rows(devices + [devices[0]])
        XCTAssertEqual(Set(twins.map(\.id)).count, twins.count)
        XCTAssertEqual(Set(twins.map { $0.accessibilityID("device-options") }).count, twins.count)
        XCTAssertEqual(rows.last?.accessibilityID("device-options"), "device-options-.restored.")
    }

    func testDirectComputerChoiceUsesTheCurrentRevisionAndKeepsIdleUsage() async throws {
        let relay = DeviceChoiceRelay(.success)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        XCTAssertEqual(model.state.workingCount, 0)
        XCTAssertEqual(model.state.providers.first?.windows.first?.remainingPercent, 75)
        let changed = await model.showDevice("pc")
        XCTAssertTrue(changed)
        XCTAssertEqual(model.state.focus?.deviceID, "pc")
        XCTAssertEqual(model.state.providers.first?.windows.first?.remainingPercent, 40)
        let request = await relay.request
        XCTAssertEqual(request?.axis, "device-select")
        XCTAssertEqual(request?.deviceID, "pc")
        XCTAssertEqual(request?.expectedRevision, 0)
    }
    func testComputerChoiceFailureOrConflictNeverClaimsSuccess() async throws {
        for mode in [DeviceChoiceRelay.ResultMode.failure, .conflict] {
            let relay = DeviceChoiceRelay(mode)
            let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
            await model.restore()
            let changed = await model.showDevice("pc")
            XCTAssertFalse(changed)
            XCTAssertEqual(model.state.focus?.deviceID, "mac")
            XCTAssertNotNil(model.errorMessage)
            XCTAssertFalse(model.busy)
        }
    }
}

private actor HandoffRelay: MobileRelayServing {
    nonisolated let endpoint: URL
    private let fallback = PairingRelay()
    private var waiting: [String: CheckedContinuation<Void, Never>] = [:]
    private var released: Set<String> = []
    private var rejectSnapshot = false

    init(_ endpoint: URL) { self.endpoint = endpoint }

    func waitForRequest(_ path: String) async -> Bool {
        let deadline = ContinuousClock.now + .seconds(5)
        while waiting[path] == nil, ContinuousClock.now < deadline { await Task.yield() }
        return waiting[path] != nil
    }
    func expireSnapshot() { rejectSnapshot = true }
    func release(_ path: String) {
        released.insert(path)
        waiting.removeValue(forKey: path)?.resume()
    }

    func get<Response: Decodable & Sendable>(_ path: String, token: String) async throws -> Response {
        if rejectSnapshot { throw MobileRelayError.rejected(401) }
        return try await fallback.get(path, token: token)
    }

    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(
        _ method: String, _ path: String, token: String?, body: Body
    ) async throws -> Response {
        if method == "DELETE", ["/v1/session", "/v1/activities"].contains(path) {
            if !released.contains(path) { await withCheckedContinuation { waiting[path] = $0 } }
            if path == "/v1/activities" { throw MobileRelayError.rejected(503) }
        }
        return try await fallback.send(method, path, token: token, body: body)
    }
}

private actor PairingRelay: MobileRelayServing {
    nonisolated let endpoint = URL(string: "https://relay.example.com")!
    private(set) var calls: [String] = []
    var claim: Result<Void, MobileRelayError> = .success(())
    func failClaims(_ error: MobileRelayError) { claim = .failure(error) }
    func get<Response: Decodable & Sendable>(_ path: String, token: String) throws -> Response {
        calls.append("GET \(path)")
        let data = Data(#"{"state":{"connection":"connected","updatedAt":1790000000,"staleAt":0,"providers":[],"sessions":[],"additionalSessionCount":0,"workingCount":0,"waitingCount":0,"unavailableCount":0},"preferences":{"providerIDs":[]},"availableProviders":[],"devices":[{"id":"d","name":"작업 PC","platform":"windows","online":true,"lastSeen":1790000000}],"notice":"The CodeRim relay is busy today."}"#.utf8)
        return try JSONDecoder().decode(Response.self, from: data)
    }
    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(_ method: String, _ path: String, token: String?, body: Body) throws -> Response {
        calls.append("\(method) \(path)")
        let json: String
        switch path {
        case "/v1/accounts": json = #"{"token":"anonymous-phone-token-0000000000000000000000","expiresAt":4102444800}"#
        case "/v1/pairing/claim": try claim.get(); json = #"{"deviceID":"d","name":"작업 PC","platform":"windows"}"#
        default: json = #"{"ok":true}"#
        }
        return try JSONDecoder().decode(Response.self, from: Data(json.utf8))
    }
}
extension MobileLifecycleTests {
    private var link: MobilePairingLink {
        MobilePairingLink(relay: URL(string: "https://relay.example.com")!, id: String(repeating: "i", count: 43), secret: String(repeating: "s", count: 43))
    }
    func testFirstScanCreatesAnAnonymousAccountThenJoinsTheComputer() async throws {
        let storage = MemoryCredentials(nil), relay = PairingRelay()
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore(); XCTAssertFalse(model.signedIn)
        let scanned = try XCTUnwrap(MobilePairingLink(link.qrPayload))
        await model.connect(scanned)
        XCTAssertTrue(model.signedIn); XCTAssertNil(model.errorMessage)
        let calls = await relay.calls
        // ActivityKit may deliver a starter token alongside pairing; it is a separate protocol.
        XCTAssertEqual(Array(calls.filter { $0 != "POST /v1/push-to-start" }.prefix(2)), ["POST /v1/accounts", "POST /v1/pairing/claim"])
        XCTAssertEqual(model.devices.first?.name, "작업 PC")
        XCTAssertEqual(model.serverNotice, "The CodeRim relay is busy today.")
        let stored = try await storage.load(); XCTAssertEqual(stored?.endpoint, link.relay)
    }
    func testLaterScansReuseTheAccountAndExplainExpiredCodes() async throws {
        let relay = PairingRelay()
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        await relay.failClaims(.rejected(401))
        await model.connect(link)
        let calls = await relay.calls
        XCTAssertFalse(calls.contains("POST /v1/accounts"))
        XCTAssertEqual(model.errorMessage, "This QR code has expired or was already used. Show a new one on your computer.")
    }
    func testAComputerOnAnotherRelayIsJoinedOnItsOwnServer() async throws {
        let relay = PairingRelay()
        let storage = MemoryCredentials(credential())
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore()
        let other = URL(string: "https://other.example.com")!
        await model.connect(MobilePairingLink(relay: other, id: link.id, secret: link.secret))
        let calls = await relay.calls
        // The restored connection may register its push-to-start token in the background at any point; only
        // the order of leaving, creating and joining matters here.
        XCTAssertEqual(Array(calls.filter { !$0.hasPrefix("GET ") && !$0.hasSuffix("/v1/push-to-start") }.prefix(3)),
                       ["POST /v1/accounts", "POST /v1/pairing/claim", "DELETE /v1/session"])
        XCTAssertNil(model.errorMessage)
        let stored = try await storage.load(); XCTAssertEqual(stored?.endpoint, other)
    }
    /// A QR code for another server that turns out to be used, expired or unreachable leaves the working
    /// connection exactly as it was.
    func testAFailedJoinOnAnotherServerKeepsTheCurrentConnection() async throws {
        let home = PairingRelay(), other = PairingRelay()
        await other.failClaims(.rejected(401))
        let storage = MemoryCredentials(credential())
        let model = MobileAppModel(credentials: storage, makeClient: { $0.host == "other.example.com" ? other : home })
        await model.restore()
        await model.connect(MobilePairingLink(relay: URL(string: "https://other.example.com")!, id: link.id, secret: link.secret))
        XCTAssertTrue(model.signedIn)
        XCTAssertEqual(model.serverAddress, "https://relay.example.com")
        let stored = try await storage.load(); XCTAssertEqual(stored?.token, "synthetic-test-token")
        let homeCalls = await home.calls, otherCalls = await other.calls
        XCTAssertFalse(homeCalls.contains("DELETE /v1/session"), "the working session was not ended")
        XCTAssertEqual(otherCalls.filter { !$0.hasPrefix("GET ") }, ["POST /v1/accounts", "POST /v1/pairing/claim", "DELETE /v1/account"],
                       "the account made for the failed join is removed again")
        XCTAssertNotNil(model.errorMessage)
    }
    /// A Mac's QR code may spell the relay with a trailing slash, a Windows PC's without: the same server.
    func testTheSameRelaySpelledDifferentlyIsNotAChangeOfServer() async throws {
        let relay = PairingRelay()
        let saved = MobileCredential(endpoint: URL(string: "https://relay.example.com/")!,
                                     session: .init(token: "synthetic-test-token", expiresAt: 4102444800))
        let model = MobileAppModel(credentials: MemoryCredentials(saved), makeClient: { _ in relay })
        await model.restore()
        await model.connect(link)
        let calls = await relay.calls
        XCTAssertFalse(calls.contains("POST /v1/accounts"))
        XCTAssertFalse(calls.contains("DELETE /v1/session"))
    }
    /// The error a failed refresh showed goes away when the relay answers again.
    func testARefreshThatSucceedsAgainClearsTheErrorItsFailureShowed() async throws {
        let relay = FlakyRelay()
        await relay.setFailure(URLError(.notConnectedToInternet))
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        XCTAssertNotNil(model.errorMessage)
        await relay.setFailure(nil)
        await model.refresh()
        XCTAssertNil(model.errorMessage)
    }
}

/// Exercises the control protocol without asking ActivityKit to create a real Activity.
private actor ActivityControlRelay: MobileRelayServing {
    nonisolated let endpoint = URL(string: "https://relay.example.com")!
    private(set) var calls: [String] = []
    private(set) var resumeToken: String?
    private(set) var resumeBody: Data?
    var rejectResume = false
    private var snapshotStatus = 200
    private var rejectedWrite: String?
    func rejectWrite(_ path: String) { rejectedWrite = path }
    private var holdSettings = false
    private var pendingSettings: CheckedContinuation<Void, Never>?
    func failResume() { rejectResume = true }
    func rejectSnapshots(_ status: Int) { snapshotStatus = status }
    func suspendSettings() { holdSettings = true }
    var settingsPending: Bool { pendingSettings != nil }
    func finishSettings() { pendingSettings?.resume(); pendingSettings = nil }
    func get<Response: Decodable & Sendable>(_ path: String, token: String) throws -> Response {
        guard snapshotStatus == 200 else { throw MobileRelayError.rejected(snapshotStatus) }
        let response = MobileSnapshotResponse(state: .disconnected, preferences: MobilePreferences(), availableProviders: [])
        return try JSONDecoder().decode(Response.self, from: JSONEncoder().encode(response))
    }
    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(
        _ method: String, _ path: String, token: String?, body: Body
    ) async throws -> Response {
        if path != "/v1/push-to-start" { calls.append("\(method) \(path)") }
        if path == rejectedWrite { throw MobileRelayError.rejected(401) }
        if path == "/v1/preferences", holdSettings {
            await withCheckedContinuation { pendingSettings = $0 }
        }
        if path == "/v1/activities/resume" {
            resumeToken = token; resumeBody = try JSONEncoder().encode(body)
            if rejectResume { throw URLError(.notConnectedToInternet) }
        }
        return try JSONDecoder().decode(Response.self, from: Data(#"{"ok":true}"#.utf8))
    }
}

extension MobileLifecycleTests {
    func testSettingsActionsKeepTheirLocalStateWhenTheFollowUpRefreshFails() async throws {
        let relay = ActivityControlRelay(), saved = credential(), storage = MemoryCredentials(saved)
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore()
        await relay.rejectSnapshots(503)
        await model.selectProvider("codex", enabled: true)
        XCTAssertEqual(model.preferences.providerIDs, ["codex"])
        await model.showAllProviders()
        XCTAssertEqual(model.preferences.providerIDs, ["codex"], "All is confirmed by a fresh snapshot, not guessed locally")
        var previouslyListed = MobileDevice(id: "mac", name: "Mac", platform: "macOS", online: false, lastSeen: 0)
        await model.removeDevice(previouslyListed)
        let unverified = await relay.calls
        XCTAssertEqual(unverified, ["PUT /v1/preferences", "PUT /v1/preferences"])
        previouslyListed.removalVersion = "previous-mac-pairing"
        await model.removeDevice(previouslyListed)
        let calls = await relay.calls, retained = try await storage.load()
        XCTAssertEqual(calls, ["PUT /v1/preferences", "PUT /v1/preferences", "POST /v1/device-removals"])
        XCTAssertEqual(retained?.token, saved.token)
        XCTAssertFalse(model.busy)
        XCTAssertNotNil(model.errorMessage)
    }

    func testUnauthorizedSettingsWritesWaitForLocalSignOut() async throws {
        for path in ["/v1/preferences", "/v1/device-removals"] {
            let deletionStarted = expectation(description: "Deleting the saved login for " + path)
            let (release, resume) = AsyncStream<Void>.makeStream()
            let storage = MemoryCredentials(credential(), beforeDelete: {
                deletionStarted.fulfill()
                for await _ in release { break }
            })
            let relay = ActivityControlRelay()
            let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
            await model.restore()
            await relay.rejectWrite(path)
            var returned = false
            let write = Task {
                if path == "/v1/preferences" {
                    await model.showAllProviders()
                } else {
                    var device = MobileDevice(id: "mac", name: "Mac", platform: "macOS", online: false, lastSeen: 0)
                    device.removalVersion = "test-pairing"
                    await model.removeDevice(device)
                }
                returned = true
            }
            await fulfillment(of: [deletionStarted], timeout: 5)
            XCTAssertFalse(returned, path)
            XCTAssertTrue(model.busy, path)
            XCTAssertFalse(model.signedIn, path)
            resume.finish()
            await write.value
            let saved = try await storage.load()
            XCTAssertNil(saved, path)
            XCTAssertFalse(model.busy, path)
        }
    }

    func testLateSettingsSuccessCannotRepopulateARevokedLogin() async throws {
        let relay = ActivityControlRelay(), storage = MemoryCredentials(credential())
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore()
        await relay.suspendSettings()
        let change = Task { await model.selectProvider("codex", enabled: true) }
        let deadline = ContinuousClock.now + .seconds(3)
        while await !relay.settingsPending, ContinuousClock.now < deadline { await Task.yield() }
        let pending = await relay.settingsPending
        guard pending else { change.cancel(); return XCTFail("The settings request did not reach the relay") }
        await relay.rejectSnapshots(401)
        await model.refresh()
        await relay.finishSettings()
        await change.value
        XCTAssertFalse(model.signedIn)
        XCTAssertFalse(model.busy)
        XCTAssertTrue(model.preferences.providerIDs.isEmpty)
        let saved = try await storage.load()
        XCTAssertNil(saved)
    }

    func testAutomaticActivityUpdatesNeverUndoStopAndExplicitStartUsesTheResumeProtocol() async throws {
        let relay = ActivityControlRelay(), saved = credential(), storage = MemoryCredentials(saved)
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore()
        await model.stopShowing()
        try await model.resumeActivityUpdates(userInitiated: false)
        var calls = await relay.calls
        XCTAssertEqual(calls, ["DELETE /v1/activities"])
        try await model.resumeActivityUpdates(userInitiated: true)
        let token = await relay.resumeToken, body = await relay.resumeBody
        XCTAssertEqual(token, saved.token)
        XCTAssertEqual(String(data: try XCTUnwrap(body), encoding: .utf8), "{}")
        // A later Stop wins over ordinary automatic updates and token registration.
        await model.stopShowing()
        try await model.resumeActivityUpdates(userInitiated: false)
        calls = await relay.calls
        XCTAssertEqual(calls, ["DELETE /v1/activities", "POST /v1/activities/resume", "DELETE /v1/activities"])
        let retained = try await storage.load()
        XCTAssertEqual(retained?.token, saved.token)
    }

    func testAFailedExplicitResumeKeepsTheExistingCredentialAndDoesNotRegisterAnActivity() async throws {
        let relay = ActivityControlRelay(), saved = credential(), storage = MemoryCredentials(saved)
        let model = MobileAppModel(credentials: storage, makeClient: { _ in relay })
        await model.restore()
        await relay.failResume()
        do {
            try await model.resumeActivityUpdates(userInitiated: true)
            XCTFail("an offline resume succeeded")
        } catch { XCTAssertEqual((error as? URLError)?.code, .notConnectedToInternet) }
        let calls = await relay.calls, retained = try await storage.load()
        XCTAssertEqual(calls, ["POST /v1/activities/resume"])
        XCTAssertTrue(model.signedIn)
        XCTAssertEqual(retained?.token, saved.token)
    }
}

private actor UnwritableCredentials: MobileCredentialStoring {
    let value: MobileCredential
    init(_ value: MobileCredential) { self.value = value }
    func load() -> MobileCredential? { value }
    func save(_ credential: MobileCredential) throws { throw MobileRelayError.keychain }
    func delete() {}
    func delete(matching expected: MobileCredential) {}
}

extension MobileLifecycleTests {
    func testPreviousRelayExpiryPreservesSavedReplacementAfterRelaunch() async throws {
        let previous = credential()
        let other = try XCTUnwrap(URL(string: "https://other.example.com"))
        let oldRelay = HandoffRelay(previous.endpoint), newRelay = PairingRelay()
        let storage = MemoryCredentials(previous)
        let client: @Sendable (URL) throws -> any MobileRelayServing = { endpoint in
            if endpoint == previous.endpoint { return oldRelay }
            return newRelay
        }
        let model = MobileAppModel(credentials: storage, makeClient: client)
        await model.restore()
        let request = MobilePairingLink(relay: other, id: link.id, secret: link.secret)
        let pairing = Task { await model.connect(request) }
        guard await oldRelay.waitForRequest("/v1/session") else {
            await oldRelay.release("/v1/session")
            await pairing.value
            XCTFail("Previous relay never received logout")
            return
        }
        let saved = try await storage.load()
        XCTAssertEqual(saved?.endpoint, other)
        let stop = Task { await model.stopActivity() }
        guard await oldRelay.waitForRequest("/v1/activities") else {
            await oldRelay.release("/v1/activities")
            await oldRelay.release("/v1/session")
            await stop.value
            await pairing.value
            XCTFail("Previous relay never received activity cleanup")
            return
        }
        await oldRelay.expireSnapshot()
        await model.refresh()
        await oldRelay.release("/v1/session")
        await pairing.value
        XCTAssertTrue(model.busy)
        let message = model.errorMessage
        await oldRelay.release("/v1/activities")
        await stop.value
        XCTAssertEqual(model.errorMessage, message)
        XCTAssertFalse(model.busy)
        XCTAssertTrue(model.signedIn)
        let reopened = MobileAppModel(credentials: storage, makeClient: client)
        await reopened.restore()
        XCTAssertTrue(reopened.signedIn)
        XCTAssertEqual(reopened.serverAddress, other.absoluteString)
    }

    func testFailedCredentialSaveRollsBackNewEnrollmentAndKeepsPreviousLogin() async throws {
        let home = PairingRelay(), other = PairingRelay()
        let saved = credential()
        let storage = UnwritableCredentials(saved)
        let model = MobileAppModel(credentials: storage, makeClient: { $0.host == "other.example.com" ? other : home })
        await model.restore()
        await model.connect(MobilePairingLink(relay: URL(string: "https://other.example.com")!, id: link.id, secret: link.secret))
        XCTAssertTrue(model.signedIn)
        XCTAssertEqual(model.serverAddress, saved.endpoint.absoluteString)
        let retained = await storage.load()
        XCTAssertEqual(retained?.token, saved.token)
        let homeCalls = await home.calls, otherCalls = await other.calls
        XCTAssertFalse(homeCalls.contains("DELETE /v1/session"))
        XCTAssertEqual(otherCalls, ["POST /v1/accounts", "POST /v1/pairing/claim", "DELETE /v1/account"])
        XCTAssertNotNil(model.errorMessage)
    }
}

private actor RestoredDeviceRelay: MobileRelayServing {
    enum Scenario { case upgrade, rollback, legacyOverlap, legacyUnique }
    nonisolated let endpoint = URL(string: "https://relay.example.com")!
    private(set) var requests: [String] = []
    private(set) var bodies: [[String: String]] = []
    private var reads = 0
    private var rolledBack = false
    private var removed = false
    private let scenario: Scenario
    private let pcID: String
    init(_ scenario: Scenario, pcID: String = "pc") { self.scenario = scenario; self.pcID = pcID }

    func get<Response: Decodable & Sendable>(_ path: String, token: String) throws -> Response {
        reads += 1
        let versioned = scenario == .upgrade ? reads > 1 : scenario == .rollback && !rolledBack
        let overlap = scenario == .legacyOverlap || (scenario == .upgrade && !versioned)
        let mac = MobileDevice(id: overlap ? "pc" : "mac", name: "Mac", platform: "macOS", online: false, lastSeen: 0,
                               removalVersion: versioned ? "selected-mac" : nil)
        let pc = MobileDevice(id: pcID, name: "PC", platform: "windows", online: false, lastSeen: 0,
                              removalVersion: versioned ? "selected-pc" : nil)
        let state = MobileActivityState(connection: "offline", updatedAt: 0, staleAt: 0, providers: [], sessions: [],
                                        additionalSessionCount: 0, workingCount: 0, waitingCount: 0, unavailableCount: 0)
        let response = MobileSnapshotResponse(state: state, preferences: MobilePreferences(), availableProviders: [],
                                              devices: removed ? [mac] : [mac, pc])
        return try JSONDecoder().decode(Response.self, from: JSONEncoder().encode(response))
    }

    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(
        _ method: String, _ path: String, token: String?, body: Body
    ) throws -> Response {
        let selection = try JSONDecoder().decode([String: String].self, from: JSONEncoder().encode(body))
        requests.append("\(method) \(path)")
        bodies.append(selection)
        if scenario == .rollback && method == "POST" { rolledBack = true; throw MobileRelayError.rejected(404) }
        if method == "POST", path == "/v1/device-removals", selection == ["deviceID": "pc", "removalVersion": "selected-pc"] {
            removed = true
        } else if scenario == .rollback, rolledBack, method == "DELETE", path == "/v1/devices/pc", selection.isEmpty {
            removed = true
        } else { throw MobileRelayError.rejected(409) }
        return try JSONDecoder().decode(Response.self, from: Data(#"{"ok":true}"#.utf8))
    }
}

extension MobileLifecycleTests {
    func testStaleRemovalRefreshesTheListAndWaitsForAnotherExplicitChoice() async throws {
        let relay = RestoredDeviceRelay(.upgrade)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        let cachedMac = try XCTUnwrap(model.devices.first { $0.name == "Mac" })
        XCTAssertEqual(cachedMac.id, "pc")
        await model.removeDevice(cachedMac)
        XCTAssertTrue(model.signedIn)
        XCTAssertEqual(model.errorMessage, "The device list changed. Select the device again to disconnect it.")
        XCTAssertEqual(model.devices.map(\.id), ["mac", "pc"])
        let first = await relay.requests
        XCTAssertTrue(first.isEmpty)
        let chosenPC = try XCTUnwrap(model.devices.first { $0.name == "PC" })
        await model.removeDevice(chosenPC)
        let final = await relay.requests, bodies = await relay.bodies
        XCTAssertEqual(final, ["POST /v1/device-removals"])
        XCTAssertEqual(bodies, [["deviceID": "pc", "removalVersion": "selected-pc"]])
        XCTAssertEqual(model.devices.map(\.id), ["mac"])
        XCTAssertNil(model.errorMessage)
    }

    func testLegacyDisconnectRequiresOneLiteralPathSegment() async throws {
        for id in ["", ".", "..", "two parts", "folder/child", "é", "50%", "name?", "name#"] {
            let relay = RestoredDeviceRelay(.legacyUnique, pcID: id)
            let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
            await model.restore()
            let selection = try XCTUnwrap(model.devices.last)
            await model.removeDevice(selection)
            let writes = await relay.requests
            XCTAssertTrue(writes.isEmpty, "Unexpected legacy request for \(id)")
            XCTAssertEqual(model.errorMessage, "Update the relay before disconnecting this computer.")
            XCTAssertEqual(model.devices.count, 2)
        }
    }

    func testRollbackRequiresExplicitReselectionBeforeLegacyDisconnect() async throws {
        let relay = RestoredDeviceRelay(.rollback)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        let pc = try XCTUnwrap(model.devices.first { $0.name == "PC" })
        await model.removeDevice(pc)
        let attempted = await relay.requests
        XCTAssertEqual(attempted, ["POST /v1/device-removals"])
        XCTAssertEqual(model.devices.map(\.id), ["mac", "pc"])
        let oldServerPC = try XCTUnwrap(model.devices.first { $0.name == "PC" })
        XCTAssertNil(oldServerPC.removalVersion)
        await model.removeDevice(oldServerPC)
        let final = await relay.requests
        XCTAssertEqual(final, ["POST /v1/device-removals", "DELETE /v1/devices/pc"])
        XCTAssertEqual(model.devices.map(\.id), ["mac"])
        XCTAssertNil(model.errorMessage)
    }

    func testLegacyRelayWithOverlappingIDsReceivesNoDeletion() async throws {
        let relay = RestoredDeviceRelay(.legacyOverlap)
        let model = MobileAppModel(credentials: MemoryCredentials(credential()), makeClient: { _ in relay })
        await model.restore()
        for device in model.devices { await model.removeDevice(device) }
        let requests = await relay.requests
        XCTAssertTrue(requests.isEmpty)
        XCTAssertEqual(model.devices.map(\.name), ["Mac", "PC"])
        XCTAssertEqual(model.errorMessage, "Two computers share a saved ID. Update the relay before disconnecting either one.")
    }
}
