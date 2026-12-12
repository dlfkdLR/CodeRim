import XCTest
#if CODERIM_RUST_ISLAND_GLYPH
import CCodeRimMobile
#endif
@testable import CodeRimMobile

final class MobileContractTests: XCTestCase {

    func testPreferenceUploadPreservesOrderFallbackAndSizeLimit() throws {
        let standard = (0..<100).map { "service-\($0)" }
        for count in [0, 1, 7, 8, 9, 99, 100, 101] {
            var ids = Array((standard + ["overflow"]).prefix(count))
            for suffix in ["", "service-0", "a,b", "/", "\"", "\u{0}", "É", "e\u{301}", "설정😀", String(repeating: "x", count: 49)] {
                if !ids.isEmpty { ids[ids.count - 1] = suffix }
                let value = MobilePreferences(providerIDs: ids)
                XCTAssertEqual(try MobileRelayClient.commandData(value), try JSONEncoder().encode(value))
            }
        }
        // A single-key request has deterministic bytes on both SDK encoder paths.
        let empty = MobilePreferences(providerIDs: [""])
        let room = 262_144 - (try JSONEncoder().encode(empty).count)
        let exact = MobilePreferences(providerIDs: [String(repeating: "a", count: room)])
        XCTAssertEqual(try MobileRelayClient.commandData(exact).count, 262_144)
        XCTAssertThrowsError(try MobileRelayClient.commandData(MobilePreferences(providerIDs: [exact.providerIDs[0] + "a"]))) {
            guard case MobileRelayError.tooLarge = $0 else { return XCTFail("Unexpected error: \($0)") }
        }
    }

    func testPairingEnvelopeByteLimitAndOriginalScanFields() throws {
        let identifier = String(repeating: "a_", count: 32)
        let secret = String(repeating: "-Z", count: 32)
        func envelope(_ address: String) -> String {
            ["CODERIM-PAIR-1", address, identifier, secret].joined(separator: "\n")
        }
        let sample = envelope("https://Relay.Example:443/")
        let link = try XCTUnwrap(MobilePairingLink(sample))
        XCTAssertEqual(link.relay.absoluteString, "https://relay.example")
        XCTAssertEqual(link.id, identifier)
        XCTAssertEqual(link.secret, secret)
        XCTAssertNil(MobilePairingLink(sample.replacingOccurrences(of: "\n", with: "\r\n")))
        XCTAssertNil(MobilePairingLink(sample + "\n"))
        XCTAssertNil(MobilePairingLink(envelope(" https://relay.example")))
        XCTAssertNil(MobilePairingLink(sample.replacingOccurrences(of: secret, with: secret + "x")))

        // Percent-encoded ASCII gives the envelope a long wire representation with short DNS labels.
        let address = "https://" + String(repeating: "%61", count: 60) + "." + String(repeating: "%62", count: 55) + ".example"
        let padding = String(repeating: "x", count: 512 - envelope(address).utf8.count)
        let limit = envelope(address + padding)
        XCTAssertEqual(limit.utf8.count, 512)
        XCTAssertNotNil(MobilePairingLink(limit))
        XCTAssertNil(MobilePairingLink(envelope(address + padding + "x")))
    }
    #if CODERIM_RUST_ISLAND_GLYPH
    func testPhoneContainsOnlyItsTwoProviderOutlines() {
        let lengths = [[148], [57, 28, 25, 24, 23, 22, 20, 16]]
        for (mark, loops) in lengths.enumerated() {
            let mark = UInt8(mark)
            XCTAssertEqual(Int(cr_glyph_contour_count(mark)), loops.count)
            for (index, expected) in loops.enumerated() {
                let span = cr_glyph_contour(mark, UInt16(index))
                XCTAssertEqual(span.count, expected)
                XCTAssertNotNil(span.points)
                XCTAssertEqual(span.points, cr_glyph_contour(mark, UInt16(index)).points)
            }
            XCTAssertNil(cr_glyph_contour(mark, UInt16(loops.count)).points)
        }
        for mark in UInt8(2)...UInt8.max {
            XCTAssertEqual(cr_glyph_contour_count(mark), 0)
            XCTAssertNil(cr_glyph_contour(mark, 0).points)
        }
    }
    #endif

    func testRestoredProviderSearchKeepsMatchingNamesIDsAndDuplicateRowsInOrder() {
        let rows = [
            MobileProviderOption(id: "duplicate", name: "Report\0One"),
            MobileProviderOption(id: "REPORT\0two", name: "Other service"),
            MobileProviderOption(id: "duplicate", name: "Report\0Three"),
            MobileProviderOption(id: "unrelated", name: "Unrelated"),
        ]
        XCTAssertEqual(rows.matchingProviderQuery("report\0"), Array(rows.prefix(3)))
        XCTAssertEqual(rows.matchingProviderQuery("no\0match"), [])
        XCTAssertEqual(rows.matchingProviderQuery(""), rows)
    }

    func testSelectionKeepsOriginalSpellingAndDuplicateOptions() throws {
        let composed = "é", decomposed = "e\u{301}"
        let available = [MobileProviderOption(id: composed, name: "First reading"),
                         MobileProviderOption(id: decomposed, name: "Second reading")]
        let saved = MobilePreferences(providerIDs: [decomposed, "claude", "codex", "claude"])
        XCTAssertEqual(saved.selectionOptions(available: available).map(\.name),
                       ["First reading", "Second reading", "Claude · not connected", "Codex · not connected"])
        let unchanged = try XCTUnwrap(saved.updating(composed, enabled: true, available: available))
        XCTAssertEqual(Array(unchanged.providerIDs[0].utf8), Array(decomposed.utf8))
        XCTAssertEqual(saved.updating("claude", enabled: false, available: available)?.providerIDs,
                       [decomposed, "codex"])
        let all = MobilePreferences()
        XCTAssertNil(all.updating(composed, enabled: false, available: available))
        let next = try XCTUnwrap(all.updating("other", enabled: true, available: available))
        XCTAssertEqual(next.providerIDs.map { Array($0.utf8) }, [composed, decomposed, "other"].map { Array($0.utf8) })
    }

    func testToggleLimitAppliesAfterRemovingEveryMatchingID() {
        let allowed = (0..<100).map { "p" + String($0) }
        let stored = MobilePreferences(providerIDs: Array(repeating: "old", count: 120) + allowed)
        XCTAssertEqual(stored.updating("old", enabled: false, available: [])?.providerIDs, allowed)
        XCTAssertNil(MobilePreferences(providerIDs: allowed).updating("new", enabled: true, available: []))
        XCTAssertNil(MobilePreferences().updating("absent", enabled: false, available: []))
    }

    func testOversizedAutomaticSelectionCanRemoveEveryEquivalentID() {
        let retained = (0..<100).map { "p" + String($0) }
        let ids = ["é", "e\u{301}"] + retained
        let available = ids.map { MobileProviderOption(id: $0, name: $0) }
        let automatic = MobilePreferences()
        XCTAssertEqual(automatic.updating("é", enabled: false, available: available)?.providerIDs, retained)
        XCTAssertNil(automatic.updating("absent", enabled: false, available: available))
        XCTAssertNil(automatic.updating("é", enabled: true, available: available))
    }

    func testRetainedDesktopSnapshotThroughRelayDecodesOnThePhone() throws {
        struct Fixture: Decodable { let response: MobileSnapshotResponse }
        let url = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "mobile-desktop-v2141", withExtension: "json"))
        let reply = try JSONDecoder().decode(Fixture.self, from: Data(contentsOf: url)).response
        XCTAssertEqual(reply.preferences.providerIDs, ["codex"])
        XCTAssertEqual(reply.devices?.first?.id, "fixture-mac")
        XCTAssertEqual(reply.state.connection, "connected")
        XCTAssertEqual(reply.state.workingCount, 1)
        XCTAssertEqual(reply.state.sessions.first?.title, "")
        XCTAssertEqual(reply.state.providers.first?.windows.first?.remainingPercent, 75)
        XCTAssertEqual(reply.state.providers.first?.windows.first?.resetsAt, 1_790_000_600)
        XCTAssertNil(reply.state.providers.first?.todayTokens)
        XCTAssertEqual(reply.pushConfigured, false)
    }

    func testEndpointRejectsInsecureURLsAndAmbiguousOrigins() throws {
        for text in ["http://example.com", "https://name:password@example.com", "https://example.com/other", "https://example.com?token=x", "https://example.com#fragment", "file:///tmp"] {
            XCTAssertThrowsError(try MobileRelayClient.validatedEndpoint(text), text)
        }
        XCTAssertEqual(try MobileRelayClient.validatedEndpoint(" https://relay.example.com/ ").host, "relay.example.com")
    }
    func testAPNsStateUsesUnixEpochAndPreservesMissingValues() throws {
        let wire = #"{"connection":"connected","updatedAt":1790000000,"staleAt":1790000090,"providers":[{"id":"codex","name":"Codex","state":"needsAuth","windows":[{"name":"Weekly","remainingPercent":null,"resetsAt":null}],"todayTokens":null,"localState":"unavailable","updatedAt":null}],"sessions":[{"providerID":"codex","phase":"unavailable","title":"","since":null}],"additionalSessionCount":0,"workingCount":0,"waitingCount":0,"unavailableCount":1}"#
        let decoded = try JSONDecoder().decode(MobileActivityState.self, from: Data(wire.utf8))
        XCTAssertNil(decoded.providers[0].todayTokens)
        XCTAssertNil(decoded.providers[0].windows[0].remainingPercent)
        XCTAssertEqual(decoded.sessions[0].phase, .unavailable)
        XCTAssertFalse(decoded.isStale(at: Date(timeIntervalSince1970: 1790000001)))
        XCTAssertTrue(decoded.isStale(at: Date(timeIntervalSince1970: 1790000090)))
        let roundtrip = try JSONDecoder().decode(MobileActivityState.self, from: JSONEncoder().encode(decoded))
        XCTAssertEqual(roundtrip, decoded)
    }
    func testSnapshotPushAvailabilityDecodesForNewAndOlderRelays() throws {
        let response = MobileSnapshotResponse(state: .disconnected, preferences: MobilePreferences(), availableProviders: [])
        var json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(response)) as? [String: Any])
        json["pushConfigured"] = true
        let enabled = try JSONDecoder().decode(MobileSnapshotResponse.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertEqual(enabled.pushConfigured, true)
        json["pushConfigured"] = false
        let disabled = try JSONDecoder().decode(MobileSnapshotResponse.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertEqual(disabled.pushConfigured, false)
        json.removeValue(forKey: "pushConfigured")
        let older = try JSONDecoder().decode(MobileSnapshotResponse.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertNil(older.pushConfigured)
    }
    func testActivityTokenRegistrationNeverCarriesPermissionToResumeAfterStop() throws {
        let registration = MobileActivityRegistration(activityID: "fixture", pushToken: String(repeating: "a", count: 64))
        let wire = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(registration)) as? [String: String])
        XCTAssertEqual(Set(wire.keys), ["activityID", "pushToken"])
        XCTAssertEqual(wire["activityID"], "fixture")
    }

    func testDisconnectedStateNeverLooksLive() {
        XCTAssertTrue(MobileActivityState.disconnected.isStale())
    }
    func testPickerStateRoundTripsAndOlderStateRemainsDecodable() throws {
        var state = MobileActivityState.disconnected
        state.providerPicker = .init(isOpen: true, page: 1, pageCount: 3, options: [.init(id: "claude", name: "Claude")])
        let encoded = try JSONEncoder().encode(state)
        let decoded = try JSONDecoder().decode(MobileActivityState.self, from: encoded)
        XCTAssertEqual(decoded, state)
        var json = try XCTUnwrap(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
        json.removeValue(forKey: "providerPicker")
        let legacy = try JSONDecoder().decode(MobileActivityState.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertNil(legacy.providerPicker)
    }

    func testScalablePickerWireMetadataAndLegacyDefaults() throws {
        let wire = #"{"isOpen":true,"page":0,"pageCount":34,"options":[],"mode":"all","groups":[{"id":"2.1","firstName":"Service 80","lastName":"Service 90","count":11}],"canGoBack":true,"isCurrentPinned":true,"canPinCurrent":true}"#
        let decoded = try JSONDecoder().decode(MobileProviderPicker.self, from: Data(wire.utf8))
        XCTAssertEqual(decoded.groups?.first?.id, "2.1")
        XCTAssertEqual(decoded.groups?.first?.count, 11)
        XCTAssertEqual(try JSONDecoder().decode(MobileProviderPicker.self, from: JSONEncoder().encode(decoded)), decoded)
        let legacy = try JSONDecoder().decode(MobileProviderPicker.self, from: Data(#"{"isOpen":true,"page":0,"pageCount":1,"options":[{"id":"codex","name":"Codex"}]}"#.utf8))
        XCTAssertNil(legacy.mode); XCTAssertNil(legacy.options.first?.isPinned)
        let request = MobileNavigation(axis: "provider-group", direction: 1, expectedRevision: 8, groupID: "2.1", pickerVersion: 2)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(request)) as? [String: Any])
        XCTAssertEqual(json["groupID"] as? String, "2.1"); XCTAssertEqual(json["pickerVersion"] as? Int, 2)
        XCTAssertNil(json["providerID"])
    }

    @MainActor
    func testDashboardPreservesProviderNamePrecedenceAndRawIDSpelling() {
        let devices = [MobileDevice(id: "mac", name: "Mac", platform: "macOS", online: true, lastSeen: 0)]
        let catalogue = [MobileProviderOption(id: "é", name: ""), MobileProviderOption(id: "e\u{301}", name: "Later"),
                         MobileProviderOption(id: "quota", name: "Catalogue")]
        func provider(_ id: String, _ name: String) -> MobileProvider {
            MobileProvider(id: id, name: name, state: "ready", windows: [], todayTokens: nil, localState: "", updatedAt: nil)
        }
        var state = MobileActivityState.disconnected
        state.providers = [provider("é", "Fallback"), provider("quota", "Other name"),
                           provider("focus", "First focus"), provider("focus", "Second focus")]
        let ids = ["e\u{301}", "é", "quota", "focus", "focus", "A\u{30a}", "Å"]
        state.sessions = ids.map { MobileSession(providerID: $0, phase: .working, since: nil) }
        let dashboard = MobileDashboardPresentation(devices: devices, catalogue: catalogue, state: state)
        let expected = ["", "", "Catalogue", "First focus", "First focus", "A\u{30a}", "Å"]
        XCTAssertEqual(dashboard.providerNames.map { Array($0.utf8) }, expected.map { Array($0.utf8) })
        XCTAssertTrue(MobileDashboardPresentation(devices: [], catalogue: catalogue, state: state).providerNames.isEmpty)

        state.providers = []
        let raw = MobileDashboardPresentation(devices: devices, catalogue: [], state: state)
        XCTAssertEqual(raw.providerNames.map { Array($0.utf8) }, ids.map { Array($0.utf8) })
    }

    func testQuotaPresentationBoundsTheDrawingWithoutChangingWireValues() throws {
        let samples: [(Double?, Double?)] = [
            (nil, nil), (.nan, nil), (.infinity, nil), (-.infinity, nil),
            (-.greatestFiniteMagnitude, 0), (-0.0, -0.0), (47.5, 47.5), (100, 100),
            (.greatestFiniteMagnitude, 100)
        ]
        for (value, expected) in samples {
            let window = MobileUsageWindow(name: "Weekly", remainingPercent: value, resetsAt: nil)
            XCTAssertEqual(window.displayRemainingPercent?.bitPattern, expected?.bitPattern)
            XCTAssertEqual(window.remainingPercent?.bitPattern, value?.bitPattern)
        }
    }

    func testLegacyPickerRangeRequiresRepresentableServiceNumbers() {
        let option = MobileProviderOption(id: "codex", name: "Codex")
        var picker = MobileProviderPicker(isOpen: true, page: 1, pageCount: 2, options: [option])
        XCTAssertEqual(picker.visibleProviderRange, 4...4)
        picker.page = 2
        XCTAssertNil(picker.visibleProviderRange)
        picker.pageCount = .max
        for page in [Int.min, -1, Int.max / 3 + 1, Int.max] {
            picker.page = page
            XCTAssertNil(picker.visibleProviderRange)
        }
        picker.page = Int.max / 3
        XCTAssertEqual(picker.visibleProviderRange, Int.max...Int.max)
        picker.options.append(.init(id: "claude", name: "Claude"))
        XCTAssertNil(picker.visibleProviderRange)
        picker.page = 0
        XCTAssertEqual(picker.visibleProviderRange, 1...2)
        picker.options = []
        XCTAssertNil(picker.visibleProviderRange)
    }

    @MainActor
    func testIslandCountsOnlyReceivedTasksWhenTheAdditionalCountIsInvalid() {
        var state = MobileActivityState.disconnected
        state.sessions = Array(repeating: .init(providerID: "codex", phase: .working, since: nil), count: 3)
        for (additional, expected) in [(Int.min, 2), (-1, 2), (0, 2), (4, 6), (Int.max - 2, Int.max), (Int.max, 2)] {
            state.additionalSessionCount = additional
            XCTAssertEqual(IslandReading(state: state, stale: false).otherSessionCount, expected)
            XCTAssertEqual(state.additionalSessionCount, additional)
        }
    }

    @MainActor
    func testIslandReadingKeepsTheTaskTitleAndSuppressesQuotaWhileOffline() throws {
        var state = MobileActivityState.disconnected
        state.connection = "connected"; state.staleAt = Date.distantFuture.timeIntervalSince1970
        state.providers = [.init(id: "sample", name: "Sample", state: "needsAuth", windows: [],
                                 todayTokens: nil, localState: "unavailable", updatedAt: nil)]
        state.sessions = [.init(providerID: "sample", phase: .working, title: "합성 👩‍💻", since: nil)]
        let needsSignIn = IslandReading(state: state, stale: false)
        XCTAssertEqual(needsSignIn.statusTitle, "Sign in required")
        XCTAssertEqual(needsSignIn.taskTitle, "합성 👩‍💻")
        state.waitingCount = 1
        state.workingCount = 2
        state.unavailableCount = 3
        state.providers[0].state = "partial"
        state.providers[0].windows = [.init(name: "Primary", remainingPercent: -0.0, resetsAt: nil),
                                     .init(name: "Secondary", remainingPercent: 125, resetsAt: nil)]
        let working = IslandReading(state: state, stale: false)
        XCTAssertEqual(working.statusTitle, "Needs input")
        XCTAssertEqual(try XCTUnwrap(working.remaining).bitPattern, (-0.0 as Double).bitPattern)
        XCTAssertEqual(working.secondaryRemaining, 100)
        let offline = IslandReading(state: state, stale: true)
        XCTAssertEqual(offline.statusSymbol, "wifi.slash")
        XCTAssertEqual(offline.taskTitle, "Check your computer’s connection")
        XCTAssertNil(offline.secondaryWindow)
        XCTAssertNil(offline.remaining)
    }

    @MainActor
    func testPickerDoesNotAdvertiseLiveWorkAfterItsActivityStales() {
        var state = MobileActivityState.disconnected
        state.connection = "connected"; state.staleAt = Date().addingTimeInterval(60).timeIntervalSince1970
        let option = MobileProviderOption(id: "codex", name: "Codex", isPinned: true, phase: "waiting")
        let picker = MobileProviderPicker(isOpen: true, page: 0, pageCount: 1, options: [option], mode: "quick")
        XCTAssertEqual(IslandQuickPicker(state: state, picker: picker).activityPhase(for: option), "waiting")
        XCTAssertNil(IslandQuickPicker(state: state, picker: picker, stale: true).activityPhase(for: option))
        state.staleAt = Date().addingTimeInterval(-1).timeIntervalSince1970
        XCTAssertNil(IslandQuickPicker(state: state, picker: picker).activityPhase(for: option))
        state.staleAt = Date().addingTimeInterval(60).timeIntervalSince1970; state.connection = "offline"
        XCTAssertNil(IslandQuickPicker(state: state, picker: picker).activityPhase(for: option))
        XCTAssertEqual(picker.options.first?.isPinned, true)
    }

}

private final class RelayResponseBoundaryProtocol: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    static func catalogData(extended: Bool) throws -> Data {
        var disconnected = MobileActivityState.disconnected
        disconnected.updatedAt = 1_800_000_000
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        let state = try encoder.encode(disconnected)
        let rows = (0..<80).map { i in
            #"{"id":"service-\#(i % 7)","name":"한글 Å \#(i)"}"#
        }.joined(separator: ",")
        let extra = extended ? #",{"name":"quoted \"service\"","id":"legacy","isPinned":true,"phase":"waiting"}"# : ""
        let json = #"{"displayProviders":[\#(rows)],"preferences":{"providerIDs":["service-6"]},"state":\#(String(decoding: state, as: UTF8.self)),"notice":"catalog","availableProviders":[\#(rows)\#(extra)]}"#
        return Data(json.utf8)
    }

    override func startLoading() {
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1",
                                       headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        do {
            let token = request.value(forHTTPHeaderField: "Authorization")
            if token == "Bearer compact-catalog" || token == "Bearer extended-catalog" {
                let body = try Self.catalogData(extended: token == "Bearer extended-catalog")
                client?.urlProtocol(self, didLoad: body.prefix(2103))
                client?.urlProtocol(self, didLoad: body.dropFirst(2103))
                client?.urlProtocolDidFinishLoading(self)
                return
            }
            if let token, token.hasPrefix("Bearer clock-") {
                let parts = token.dropFirst("Bearer clock-".count).split(separator: "-")
                var data = String(decoding: try Self.catalogData(extended: false), as: UTF8.self)
                data = data.replacingOccurrences(of: #""state":{"#, with: #""state":{"evaluatedAt":\#(parts[0]),"#)
                data = data.replacingOccurrences(of: "한글 Å 0", with: String(parts[1]))
                client?.urlProtocol(self, didLoad: Data(data.utf8))
                client?.urlProtocolDidFinishLoading(self)
                return
            }
            let body: Data
            switch request.url?.path {
            case "/v1/pairing/poll":
                body = Data(#"{"pending":true}"#.utf8)
            case "/v1/preferences":
                body = Data(#"{"ok":true}"#.utf8)
            default:
                let snapshot = MobileSnapshotResponse(state: .disconnected, preferences: .init(providerIDs: ["sample"]),
                                                      availableProviders: [.init(id: "sample", name: "표시")])
                body = try JSONEncoder().encode(snapshot)
            }
            client?.urlProtocol(self, didLoad: body)
            client?.urlProtocol(self, didLoad: Data(repeating: 32, count: 524_288 - body.count))
            if request.value(forHTTPHeaderField: "Authorization") == "Bearer overflow" {
                client?.urlProtocol(self, didLoad: Data([32]))
            }
            client?.urlProtocolDidFinishLoading(self)
        } catch { client?.urlProtocol(self, didFailWithError: error) }
    }

    override func stopLoading() {}
}

extension MobileContractTests {
    @MainActor
    func testPairingPollSizeLimitAndSubsequentSettingsWrite() async throws {
        let client = try MobileRelayClient(endpoint: URL(string: "https://fixture.invalid")!,
                                           protocolClasses: [RelayResponseBoundaryProtocol.self])
        let poll: MobilePairingPoll = try await client.send("POST", "/v1/pairing/poll", token: "exact", body: MobileEmpty())
        XCTAssertEqual(poll.pending, true)
        do {
            let _: MobilePairingPoll = try await client.send("POST", "/v1/pairing/poll", token: "overflow", body: MobileEmpty())
            XCTFail("A pairing reply over 512 KiB must fail")
        } catch MobileRelayError.tooLarge {}
        let preferences: MobileOK = try await client.send("PUT", "/v1/preferences", token: "next", body: MobilePreferences())
        XCTAssertTrue(preferences.ok)
    }

    @MainActor
    func testForegroundSnapshotClocksAndCatalogChangesOverTheSameConnection() async throws {
        let client = try MobileRelayClient(endpoint: URL(string: "https://fixture.invalid")!,
                                           protocolClasses: [RelayResponseBoundaryProtocol.self])
        var saved: MobileSnapshotResponse?
        for (index, seconds) in ["1804000000", "1804000000.001", "1804000000.02", "1804000001"].enumerated() {
            let variant = index % 3 == 2 ? "changed" : "same"
            let input = "clock-" + seconds + "-" + variant
            var response: MobileSnapshotResponse = try await client.get("/v1/snapshot", token: input)
            XCTAssertEqual(response.state.evaluatedAt?.bitPattern, Double(seconds)!.bitPattern)
            XCTAssertEqual(response.availableProviders.first?.name, variant)
            if index == 0 {
                response.availableProviders.removeAll()
                response.state.evaluatedAt = -10
                saved = response
            }
        }
        XCTAssertEqual(saved?.state.evaluatedAt, -10)
        XCTAssertEqual(saved?.availableProviders.count, 0)
    }

    @MainActor
    func testCompleteCatalogOnSnapshotAndViewRoutes() async throws {
        let client = try MobileRelayClient(endpoint: URL(string: "https://fixture.invalid")!,
                                           protocolClasses: [RelayResponseBoundaryProtocol.self])
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        for extended in [false, true] {
            let data = try RelayResponseBoundaryProtocol.catalogData(extended: extended)
            let expected = try JSONDecoder().decode(MobileSnapshotResponse.self, from: data)
            let token = extended ? "extended-catalog" : "compact-catalog"
            let snapshot: MobileSnapshotResponse = try await client.get("/v1/snapshot", token: token)
            let view: MobileSnapshotResponse = try await client.send("POST", "/v1/view", token: token, body: MobileEmpty())
            for actual in [snapshot, view] {
                XCTAssertEqual(try encoder.encode(actual), try encoder.encode(expected))
                XCTAssertEqual(actual.availableProviders.count, extended ? 81 : 80)
            }
        }
    }

    @MainActor
    func testSnapshotLimitAndNextViewResponse() async throws {
        let client = try MobileRelayClient(endpoint: URL(string: "https://fixture.invalid")!,
                                           protocolClasses: [RelayResponseBoundaryProtocol.self])
        let exact: MobileSnapshotResponse = try await client.get("/v1/snapshot", token: "exact")
        XCTAssertEqual(exact.availableProviders.first?.name, "표시")
        do {
            let _: MobileSnapshotResponse = try await client.get("/v1/snapshot", token: "overflow")
            XCTFail("A snapshot one byte over the limit must fail")
        } catch MobileRelayError.tooLarge {}
        let view: MobileSnapshotResponse = try await client.send("POST", "/v1/view", token: "next", body: MobileEmpty())
        XCTAssertEqual(view.preferences.providerIDs, ["sample"])
    }
}
