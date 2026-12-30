import ActivityKit
import Foundation
import XCTest
@testable import CodeRimPhone

final class PhoneUnitTests: XCTestCase {
    let payload = "CODERIM-PAIR-1\nhttps://fixture.invalid\nfixture-pairing-id\nfixture-pairing-secret"
    let context: Wire = ["now": .integer(1_000), "permitted": .bool(true), "foreground": .bool(true)]
    let saved = #"{"endpoint":"https://fixture.invalid","token":"fixture-only-credential-do-not-connect","expiresAt":1}"#

    func fixture() throws -> Data {
        let url = try XCTUnwrap(Bundle.main.url(forResource: "phone", withExtension: "json"))
        return try Data(contentsOf: url)
    }

    func testQrPairingRejectsLegacyUrlsAndExtraFields() {
        XCTAssertTrue(Client.valid(payload))
        XCTAssertFalse(Client.valid(payload + "\n"))
        XCTAssertFalse(Client.valid("coderim://pair?value=invalid"))
        XCTAssertFalse(Client.valid(payload.replacingOccurrences(of: "https", with: "http")))
        XCTAssertFalse(Client.valid(payload.replacingOccurrences(of: "fixture.invalid", with: "user@fixture.invalid")))
    }

    func testEnrollmentRequiresSaveAndCompensatesFailure() throws {
        let engine = try PhoneSession()
        func receive(_ id: Int64, _ data: String) throws -> Frame {
            try engine.step(["action": "received", "id": .integer(id), "status": .integer(200)],
                            context: context, data: Data(data.utf8))
        }
        let first = try engine.step(["action": "begin",
            "intent": ["kind": "connect", "payload": .string(payload)]], context: context)
        XCTAssertEqual(first.work.request?.url, "https://fixture.invalid/v1/accounts")
        XCTAssertNil(first.work.request?.bearer)
        let second = try receive(1, #"{"token":"fixture-only-credential-do-not-connect","expiresAt":5000}"#)
        XCTAssertEqual(second.work.request?.url, "https://fixture.invalid/v1/pairing/claim")
        let third = try receive(2, #"{"deviceID":"fixture-mac","platform":"macOS","name":"Studio"}"#)
        XCTAssertNotNil(third.work.vault?.stored)
        XCTAssertNil(third.screen.connectionID)
        let rollback = try engine.step(["action": "saved", "id": .integer(3), "success": .bool(false)], context: context)
        XCTAssertEqual(rollback.work.request?.method, "DELETE")
        XCTAssertEqual(rollback.work.request?.url, "https://fixture.invalid/v1/account")
        let done = try receive(4, #"{"ok":true}"#)
        XCTAssertTrue(done.screen.warning)
        XCTAssertNil(done.screen.connectionID)
    }

    func testDashboardAndActivityKeepTheRelayContentState() throws {
        let engine = try PhoneSession()
        let start = try engine.step(["action": "begin", "intent": ["kind": "restore", "stored": .string(saved)]],
                                    context: context)
        XCTAssertEqual(start.work.request?.method, "GET")
        XCTAssertNil(start.work.request?.body)
        let read = try engine.step(["action": "received", "id": .integer(1), "status": .integer(200)],
                                   context: context, data: fixture())
        let state = try XCTUnwrap(read.screen.state)
        XCTAssertEqual(read.work.activity, "start")
        XCTAssertEqual(read.screen.choices?.devices.count, 2)
        XCTAssertEqual(read.screen.card?.remaining, "73%")
        let attributes = CodeRimActivityAttributes(connectionID: try XCTUnwrap(read.screen.connectionID))
        XCTAssertEqual(attributes.connectionID.count, 64)
        let encoded = try JSONEncoder().encode(state)
        let restored = try JSONDecoder().decode(CodeRimActivityAttributes.ContentState.self, from: encoded)
        XCTAssertEqual(restored, state)
        let card = try Client.card(restored, now: Date(timeIntervalSince1970: 1_000))
        XCTAssertEqual(card.provider, "Codex")
        XCTAssertEqual(card.fraction, 0.73)
        let stale = try Client.card(restored, now: Date(timeIntervalSince1970: 1_660))
        XCTAssertTrue(stale.offline)
        XCTAssertEqual(stale.remaining, "—")
        XCTAssertTrue(stale.sessions.isEmpty)
        let picker = try XCTUnwrap(card.controls?.picker)
        let command = try JSONDecoder().decode(Wire.self, from: Data(picker.command.utf8))
        let call = try Client.prepare(command, stored: saved, connectionID: attributes.connectionID)
        XCTAssertEqual(call.url, "https://fixture.invalid/v1/view")
        XCTAssertThrowsError(try Client.prepare(command, stored: saved, connectionID: "old-login"))
        XCTAssertThrowsError(try Client.prepare(["kind": "deleteAccount"], stored: saved,
                                                connectionID: attributes.connectionID))
        XCTAssertTrue(try Client.receive(command, reply: .init(status: 200, data: fixture()), previous: restored).accepted)
    }

    func testSimulatedPushStartAndActivityUseOnlyThePairedRelay() throws {
        var source = try XCTUnwrap(JSONSerialization.jsonObject(with: fixture()) as? [String: Any])
        source["pushConfigured"] = true
        let response = try JSONSerialization.data(withJSONObject: source)
        for supported in [false, true] {
            let engine = try PhoneSession()
            let cx: Wire = ["now": .integer(1_000), "permitted": .bool(true), "foreground": .bool(true),
                            "supportsPush": .bool(supported)]
            _ = try engine.step(["action": "begin", "intent": ["kind": "restore", "stored": .string(saved)]],
                                context: cx)
            let state = try engine.step(["action": "received", "id": .integer(1), "status": .integer(200)],
                                        context: cx, data: response)
            XCTAssertEqual(state.screen.push, supported)
            guard supported else { continue }
            let connection = try XCTUnwrap(state.screen.connectionID)
            for (id, path) in [("", "push-to-start"), ("test-activity", "activities")] {
                let command = PushObserver.registration(Data(repeating: 0xab, count: 32), id)
                let call = try Client.prepare(command, stored: saved, connectionID: connection)
                XCTAssertEqual(call.method, "POST")
                XCTAssertEqual(call.url, "https://fixture.invalid/v1/" + path)
                let body = Data(try XCTUnwrap(call.body).utf8)
                let payload = try XCTUnwrap(JSONSerialization.jsonObject(with: body) as? [String: String])
                XCTAssertEqual(payload["pushToken"], String(repeating: "ab", count: 32))
                XCTAssertEqual(payload["activityID"], id.isEmpty ? nil : id)
                XCTAssertThrowsError(try Client.prepare(command, stored: saved, connectionID: "old-connection"))
                let reply = HTTPReply(status: 200, data: Data(#"{"ok":true}"#.utf8))
                XCTAssertTrue(try Client.receive(command, reply: reply).accepted)
                XCTAssertFalse(try Client.receive(command, reply: .init(status: 403)).accepted)
            }
        }
    }

    func testPermissionAndForegroundIntervalFollowTheCurrentResponse() throws {
        var sample = try XCTUnwrap(JSONSerialization.jsonObject(with: fixture()) as? [String: Any])
        sample["pushConfigured"] = true
        let body = try JSONSerialization.data(withJSONObject: sample)
        let engine = try PhoneSession()
        func context(_ allowed: Bool) -> Wire {
            ["now": .integer(1_000), "permitted": .bool(allowed), "foreground": .bool(true),
             "supportsPush": .bool(true)]
        }
        let initial = try engine.step(["action": "begin",
                                       "intent": ["kind": "restore", "stored": .string(saved)]],
                                      context: context(false))
        let denied = try engine.step(["action": "received", "id": .integer(Int64(initial.work.id)),
                                      "status": .integer(200)], context: context(false), data: body)
        XCTAssertFalse(denied.screen.permitted)
        XCTAssertFalse(denied.screen.push)
        XCTAssertEqual(denied.work.activity, "none")
        XCTAssertEqual(denied.screen.refreshSeconds, 5)
        func read(_ status: Int64, _ data: Data) throws -> Frame {
            let start = try engine.step(["action": "begin", "intent": ["kind": "refresh"]], context: context(true))
            return try engine.step(["action": "received", "id": .integer(Int64(start.work.id)),
                                    "status": .integer(status)], context: context(true), data: data)
        }
        XCTAssertEqual(try read(0, Data()).screen.refreshSeconds, 20)
        XCTAssertEqual(try read(429, Data()).screen.refreshSeconds, 60)
        let recovered = try read(200, body)
        XCTAssertEqual(recovered.screen.refreshSeconds, 5)
        XCTAssertTrue(recovered.screen.permitted && recovered.screen.push)
        XCTAssertNil(recovered.screen.notice)
        sample["notice"] = "Busy"
        let busy = try read(200, JSONSerialization.data(withJSONObject: sample))
        XCTAssertEqual(busy.screen.refreshSeconds, 60)
    }

    @MainActor
    func testPushRegistrationRetriesAreBoundedEvenWhenTheRelayStaysOffline() async throws {
        let engine = try PhoneSession()
        let start = try engine.step(["action": "begin", "intent": ["kind": "restore", "stored": .string(saved)]],
                                    context: context)
        let binding = try XCTUnwrap(start.screen.connectionID)
        let store = MemoryConnection(saved)
        for (id, replies, expected, success) in [
            ("", [0, 0, 0, 0], [5, 30, 120], false),
            ("activity", [500, 500, 500, 500, 500, 500], [2, 5, 15, 30, 60], false),
            ("activity", [429, 200], [60], true),
            ("", [400], [], false),
            ("activity", [403], [], false),
            ("", [200], [], true),
        ] {
            let wire = PushObserver.registration(Data(repeating: 0xab, count: 32), id)
            let relay = RegistrationReplies(replies)
            var delays: [Int] = []
            let accepted = await PushObserver.submit(wire, connection: binding, store: store,
                                                      transport: relay, current: { true }) { delay in
                delays.append(delay)
                if delays.count > expected.count { throw CancellationError() }
            }
            let calls = await relay.count
            XCTAssertEqual(accepted, success)
            XCTAssertEqual(calls, replies.count)
            XCTAssertEqual(delays, expected)
        }
    }

    @MainActor
    func testPushRegistrationStopsAfterAnAccountOrTokenChange() async throws {
        let engine = try PhoneSession()
        let start = try engine.step(["action": "begin", "intent": ["kind": "restore", "stored": .string(saved)]],
                                    context: context)
        let binding = try XCTUnwrap(start.screen.connectionID)
        let wire = PushObserver.registration(Data(repeating: 0xab, count: 32), "")
        for tokenRotated in [true, false] {
            let store = MemoryConnection(saved)
            let relay = RegistrationReplies([0, 200])
            var current = true
            let accepted = await PushObserver.submit(wire, connection: binding, store: store,
                                                      transport: relay, current: { current }) { _ in
                if tokenRotated { current = false }
                else { try await store.replace(nil) }
            }
            let calls = await relay.count
            XCTAssertFalse(accepted)
            XCTAssertEqual(calls, 1)
        }
    }

    func testInterruptedStopReconcilesWithTheNextFreshReadingOnRelaunch() throws {
        let first = try PhoneSession()
        let cx: Wire = ["now": .integer(1_000), "permitted": .bool(true), "foreground": .bool(true),
                        "supportsPush": .bool(true)]
        var sample = try XCTUnwrap(JSONSerialization.jsonObject(with: fixture()) as? [String: Any])
        sample["pushConfigured"] = true
        let body = try JSONSerialization.data(withJSONObject: sample)
        _ = try first.step(["action": "begin", "intent": ["kind": "restore", "stored": .string(saved)]],
                           context: cx)
        _ = try first.step(["action": "received", "id": .integer(1), "status": .integer(200)],
                           context: cx, data: body)
        let stop = try first.step(["action": "begin", "intent": ["kind": "stop"]], context: cx)
        XCTAssertTrue(stop.screen.suppressed)
        let record = try XCTUnwrap(stop.activityRecord)
        let offline = try first.step(["action": "received", "id": .integer(2), "status": .integer(0)],
                                     context: cx)
        XCTAssertEqual(offline.activityRecord, record)
        let second = try PhoneSession()
        let relaunch: Wire = ["now": .integer(1_001), "permitted": .bool(true), "foreground": .bool(true),
                              "supportsPush": .bool(true), "savedActivity": .string(record)]
        _ = try second.step(["action": "begin", "intent": ["kind": "restore", "stored": .string(saved)]],
                            context: relaunch)
        let retry = try second.step(["action": "received", "id": .integer(1), "status": .integer(200)],
                                    context: relaunch, data: body)
        XCTAssertEqual(retry.work.request?.url, "https://fixture.invalid/v1/activities")
        XCTAssertEqual(retry.work.request?.method, "DELETE")
        let ack = try second.step(["action": "received", "id": .integer(2), "status": .integer(200)],
                                  context: cx, data: Data(#"{"ok":true}"#.utf8))
        XCTAssertNil(ack.work.request)
        XCTAssertNotEqual(ack.activityRecord, record)
        XCTAssertNotNil(ack.activityRecord)
        XCTAssertTrue(ack.screen.suppressed)
        _ = try second.step(["action": "begin", "intent": ["kind": "refresh"]], context: cx)
        let next = try second.step(["action": "received", "id": .integer(3), "status": .integer(200)],
                                   context: cx, data: body)
        XCTAssertNil(next.work.request)
        XCTAssertEqual(next.work.activity, "none")
    }

    func testSignOutStopsLocallyEvenWhenRelayUnavailable() throws {
        let engine = try PhoneSession()
        _ = try engine.step(["action": "begin", "intent": ["kind": "restore", "stored": .string(saved)]],
                            context: context)
        _ = try engine.step(["action": "received", "id": .integer(1), "status": .integer(200)],
                            context: context, data: fixture())
        let local = try engine.step(["action": "begin", "intent": ["kind": "signOut"]], context: context)
        XCTAssertNil(local.screen.connectionID)
        XCTAssertNil(local.screen.card)
        XCTAssertEqual(local.work.activity, "stop")
        XCTAssertNotNil(local.work.vault)
        XCTAssertNil(local.work.vault?.stored)
        let remote = try engine.step(["action": "saved", "id": .integer(2), "success": .bool(true)], context: context)
        XCTAssertEqual(remote.work.request?.url, "https://fixture.invalid/v1/session")
        let failed = try engine.step(["action": "received", "id": .integer(3), "status": .integer(0)], context: context)
        XCTAssertTrue(failed.screen.warning)
        XCTAssertNil(failed.screen.connectionID)
    }

    func testExpiredAdditionalPairingKeepsCurrentDashboard() throws {
        XCTAssertEqual(HTTPS.bodyLimit(status: 401, path: "/v1/pairing/claim"), 1_024)
        XCTAssertNil(HTTPS.bodyLimit(status: 401, path: "/v1/snapshot"))
        let engine = try PhoneSession()
        _ = try engine.step(["action": "begin", "intent": ["kind": "restore", "stored": .string(saved)]],
                            context: context)
        let old = try engine.step(["action": "received", "id": .integer(1), "status": .integer(200)],
                                  context: context, data: fixture())
        let claim = try engine.step(["action": "begin", "intent": ["kind": "connect", "payload": .string(payload)]],
                                    context: context)
        XCTAssertEqual(claim.work.request?.url, "https://fixture.invalid/v1/pairing/claim")
        let expired = try engine.step(["action": "received", "id": .integer(2), "status": .integer(401)],
                                      context: context, data: Data(#"{"error":"pairing_expired"}"#.utf8))
        XCTAssertEqual(expired.screen.connectionID, old.screen.connectionID)
        XCTAssertEqual(expired.screen.card?.remaining, "73%")
        XCTAssertEqual(expired.activityRecord, old.activityRecord)
        XCTAssertTrue(expired.screen.warning)
        XCTAssertNil(expired.work.vault)
        XCTAssertNil(expired.work.request)
        XCTAssertEqual(expired.work.activity, "none")

        _ = try engine.step(["action": "begin", "intent": ["kind": "connect", "payload": .string(payload)]],
                            context: context)
        let signedOut = try engine.step(["action": "received", "id": .integer(3), "status": .integer(401)],
                                        context: context, data: Data(#"{"error":"sign_in_required"}"#.utf8))
        XCTAssertNil(signedOut.screen.connectionID)
        XCTAssertNil(signedOut.activityRecord)
        XCTAssertNotNil(signedOut.work.vault)
    }

    func testLiveActivitySurvivesControllerRecreation() throws {
        func resume(_ now: Int64, _ record: String?, active: Bool, body: Data) throws -> (PhoneSession, Frame) {
            let engine = try PhoneSession()
            let cx: Wire = ["now": .integer(now), "permitted": .bool(true), "foreground": .bool(true),
                            "active": .bool(active), "savedActivity": record.map(Wire.string) ?? .null]
            _ = try engine.step(["action": "begin", "intent": ["kind": "restore", "stored": .string(saved)]],
                                context: cx)
            return (engine, try engine.step(["action": "received", "id": .integer(1), "status": .integer(200)],
                                            context: cx, data: body))
        }
        let (first, started) = try resume(1_000, nil, active: false, body: fixture())
        XCTAssertEqual(started.work.activity, "start")
        let automatic = try XCTUnwrap(started.activityRecord)
        let stopped = try first.step(["action": "begin", "intent": ["kind": "stop"]], context: context)
        let manual = try XCTUnwrap(stopped.activityRecord)
        XCTAssertNotEqual(automatic, manual)
        let (_, quiet) = try resume(1_001, manual, active: false, body: fixture())
        XCTAssertEqual(quiet.work.activity, "none")
        XCTAssertEqual(quiet.activityRecord, manual)

        var snapshot = try XCTUnwrap(JSONSerialization.jsonObject(with: fixture()) as? [String: Any])
        var state = try XCTUnwrap(snapshot["state"] as? [String: Any])
        state["sessions"] = []
        state["workingCount"] = 0
        snapshot["state"] = state
        let idle = try JSONSerialization.data(withJSONObject: snapshot)
        let (_, waiting) = try resume(1_004, automatic, active: true, body: idle)
        XCTAssertEqual(waiting.work.activity, "none")
        let timer = try XCTUnwrap(waiting.activityRecord)
        let (_, almost) = try resume(1_123, timer, active: true, body: idle)
        XCTAssertEqual(almost.work.activity, "none")
        XCTAssertEqual(almost.activityRecord, timer)
        let (_, elapsed) = try resume(1_124, timer, active: true, body: idle)
        XCTAssertEqual(elapsed.work.activity, "stop")
        XCTAssertNil(elapsed.activityRecord)
    }

    @MainActor
    func testDashboardKeepsTheLastSelectionDuringARefreshExactlyOnce() async {
        let transport = DashboardTransport()
        let model = PhoneModel(store: MemoryConnection(Fixture.saved), activityStore: nil, transport: transport)
        await model.restore()
        XCTAssertEqual(model.screen?.choices?.devices.first(where: \.selected)?.id, "computer-1")
        await transport.duringNextRead {
            XCTAssertTrue(model.busy)
            XCTAssertFalse(model.selectionBusy)
            await model.select(.provider, id: "claude")
            await model.select(.device, id: "computer-2")
        }
        await model.refresh()
        XCTAssertEqual(model.screen?.choices?.devices.first(where: \.selected)?.id, "computer-2")
        XCTAssertTrue(model.screen?.card?.offline == true)
        await model.refresh()
        let requests = await transport.selections
        XCTAssertEqual(requests, 1)
    }

    @MainActor
    func testDashboardDropsPendingSelectionOnBackgrounding() async {
        let transport = DashboardTransport()
        let model = PhoneModel(store: MemoryConnection(Fixture.saved), activityStore: nil, transport: transport)
        await model.restore()
        await transport.duringNextRead {
            await model.select(.device, id: "computer-2")
            model.setForeground(false)
            model.setForeground(true)
        }
        await model.refresh()
        let requests = await transport.selections
        XCTAssertEqual(requests, 0)
        XCTAssertEqual(model.screen?.choices?.devices.first(where: \.selected)?.id, "computer-1")
    }

    @MainActor
    func testFailedLocalLogoutRelaunchOnlyRetriesRemoval() async throws {
        let connection = MemoryConnection(saved)
        let activity = MemoryConnection(nil)
        let first = PhoneModel(store: connection, activityStore: activity,
                               transport: SyntheticPhoneTransport(snapshot: try fixture()))
        await first.restore()
        await connection.lockNextRemoval()
        await first.run(["kind": "signOut"])
        XCTAssertTrue(first.screen?.needsRemoval == true)
        XCTAssertNil(first.screen?.connectionID)
        let retry = try await activity.load()
        XCTAssertNotNil(retry)
        XCTAssertFalse(retry?.contains("fixture-only") == true)
        let transport = RegistrationReplies([])
        let next = PhoneModel(store: connection, activityStore: activity, transport: transport)
        await next.restore()
        XCTAssertNil(next.screen?.connectionID)
        XCTAssertFalse(next.screen?.needsRemoval == true)
        let calls = await transport.count
        XCTAssertEqual(calls, 0)
        let stored = try await connection.load()
        let checkpoint = try await activity.load()
        XCTAssertNil(stored)
        XCTAssertNil(checkpoint)
    }

    @MainActor
    func testModelRestoresLocalStopAndClearsItOnSignOut() async throws {
        let connection = MemoryConnection(saved)
        let activity = MemoryConnection(nil)
        let transport = SyntheticPhoneTransport(snapshot: try fixture())
        let first = PhoneModel(store: connection, activityStore: activity, transport: transport)
        await first.restore()
        await first.run(["kind": "stop"])
        let stopped = try await activity.load()
        XCTAssertNotNil(stopped)
        let second = PhoneModel(store: connection, activityStore: activity, transport: transport)
        await activity.lockNextRead()
        await second.restore()
        XCTAssertFalse(second.restored)
        XCTAssertNotNil(second.localError)
        await second.refresh()
        XCTAssertTrue(second.restored)
        XCTAssertNil(second.localError)
        XCTAssertNotNil(second.screen?.connectionID)
        await second.refresh()
        let restored = try await activity.load()
        let writes = await activity.writes
        XCTAssertEqual(restored, stopped)
        XCTAssertEqual(writes, 1)
        await second.run(["kind": "signOut"])
        let cleared = try await activity.load()
        XCTAssertNil(cleared)
        XCTAssertNil(second.screen?.connectionID)
    }
}

// Deliver a tap while a snapshot is actually in flight without timing sleeps.
private actor DashboardTransport: HTTPTransport {
    private let relay = Fixture()
    private var onRead: (@MainActor @Sendable () async -> Void)?
    private(set) var selections = 0

    func duringNextRead(_ action: @escaping @MainActor @Sendable () async -> Void) {
        onRead = action
    }

    func send(_ call: HTTPCall) async -> HTTPReply {
        if call.url.hasSuffix("/snapshot"), let action = onRead {
            onRead = nil
            await action()
        }
        if call.url.hasSuffix("/view") { selections += 1 }
        return await relay.send(call)
    }
}

private actor RegistrationReplies: HTTPTransport {
    let replies: [Int]
    private(set) var count = 0
    init(_ replies: [Int]) { self.replies = replies }
    func send(_ call: HTTPCall) async -> HTTPReply {
        defer { count += 1 }
        let code = count < replies.count ? replies[count] : 400
        return HTTPReply(status: code, data: code == 200 ? Data(#"{"ok":true}"#.utf8) : Data())
    }
}

private actor MemoryConnection: ConnectionStore {
    private enum Failure: Error { case locked }
    private var value: String?
    private var locked = false
    private var lockedRemoval = false
    private(set) var writes = 0
    init(_ value: String?) { self.value = value }
    func lockNextRead() { locked = true }
    func lockNextRemoval() { lockedRemoval = true }
    func load() throws -> String? {
        if locked { locked = false; throw Failure.locked }
        return value
    }
    func replace(_ stored: String?) throws {
        if stored == nil, lockedRemoval { lockedRemoval = false; throw Failure.locked }
        value = stored
        writes += 1
    }
}

private struct SyntheticPhoneTransport: HTTPTransport {
    let snapshot: Data
    func send(_ call: HTTPCall) async -> HTTPReply {
        if call.url == "https://fixture.invalid/v1/snapshot" { return HTTPReply(status: 200, data: snapshot) }
        return .offline
    }
}
