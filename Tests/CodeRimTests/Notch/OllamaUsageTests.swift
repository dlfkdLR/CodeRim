import XCTest
@testable import CodeRim

/// Parses `GET /api/usage`, covering modern (Pro 20/60/100/500) and legacy
/// plan shapes.
final class NotchOllamaUsageTests: XCTestCase {
    private let modernResponse = """
    {
      "activity": { "cost": "0.00000",
        "period": { "type": "last_4_weeks",
          "starting_at": "2026-08-17T00:00:00Z",
          "ending_at": "2026-09-08T08:28:05.581584229Z" }, "models": [] },
      "limits": { "monthly": { "usage": 0.152, "models": [
        { "name": "glm-5.3", "request_count": 468 },
        { "name": "glm-5.3-flash", "request_count": 1176 },
        { "name": "deepseek-v4-flash:0731", "request_count": 3415 } ] } }
    }
    """

    private let legacyResponse = """
    {
      "limits": {
        "session": { "usage": 0.12, "models": [{ "name": "gpt-oss:120b", "request_count": 7 }] },
        "weekly":  { "usage": 0.41, "models": [{ "name": "gpt-oss:120b", "request_count": 86 }] }
      },
      "activity": { "cost": "0.10", "period": { "type": "last_4_weeks" } }
    }
    """

    func testModernHeadlineIsMonthlyUsageFraction() throws {
        let result = try OllamaUsage.parse(modernResponse)
        XCTAssertEqual(result.headlineID, "monthly")
        XCTAssertEqual(result.windows.first { $0.id == "monthly" }?.usedFraction, 0.152)
    }

    func testModernPerModelRows() throws {
        let result = try OllamaUsage.parse(modernResponse)
        let modelRows = result.windows.filter { $0.id.hasPrefix("monthly.") }
        XCTAssertEqual(modelRows.count, 3)
        XCTAssertEqual(modelRows.first?.label, "glm-5.3")
        XCTAssertEqual(modelRows.first?.used, 468)
        XCTAssertNil(modelRows.first?.usedFraction)
    }

    func testModernHasNoResetDateBecauseApiDoesNotExposeBillingCycle() throws {
        let result = try OllamaUsage.parse(modernResponse)
        XCTAssertNil(result.windows.first { $0.id == "monthly" }?.resetsAt)
    }

    func testLegacyHasSessionAndWeeklyWindows() throws {
        let result = try OllamaUsage.parse(legacyResponse)
        XCTAssertNotNil(result.windows.first { $0.id == "session" })
        XCTAssertNotNil(result.windows.first { $0.id == "weekly" })
        XCTAssertNil(result.windows.first { $0.id == "monthly" })
    }

    func testLegacyHeadlineIsWeekly() throws {
        XCTAssertEqual(try OllamaUsage.parse(legacyResponse).headlineID, "weekly")
    }

    func testLegacyModelRows() throws {
        let result = try OllamaUsage.parse(legacyResponse)
        XCTAssertEqual(result.windows.first { $0.id == "session.gpt-oss:120b" }?.used, 7)
        XCTAssertEqual(result.windows.first { $0.id == "weekly.gpt-oss:120b" }?.used, 86)
    }

    func testEmptyUsageThrowsNothingMetered() {
        let empty = """
        { "activity": { "cost": "0.00", "period": {}, "models": [] },
          "limits": { "monthly": { "usage": 0, "models": [] } } }
        """
        XCTAssertThrowsError(try OllamaUsage.parse(empty)) { error in
            guard case NotchProviderError.nothingMetered = error else {
                return XCTFail("expected nothingMetered, got \(error)")
            }
        }
    }

    func testModelsOnlyWithZeroUsage() throws {
        let noFraction = """
        { "activity": { "period": { "ending_at": "2026-09-08T08:28:05Z" } },
          "limits": { "monthly": { "usage": 0,
            "models": [ { "name": "tiny", "request_count": 3 } ] } } }
        """
        let result = try OllamaUsage.parse(noFraction)
        XCTAssertNil(result.headlineID)
        XCTAssertEqual(result.windows.count, 1)
        XCTAssertEqual(result.windows.first?.label, "tiny")
        XCTAssertEqual(result.windows.first?.used, 3)
    }

    func testGarbageThrowsBadResponse() {
        XCTAssertThrowsError(try OllamaUsage.parse("not json")) { error in
            guard case NotchProviderError.badResponse = error else {
                return XCTFail("expected badResponse, got \(error)")
            }
        }
    }
}

@MainActor
final class NotchOllamaProviderTests: XCTestCase {
    func testStaysHiddenWithoutAKey() async {
        let provider = OllamaNotchProvider(key: { nil })
        XCTAssertFalse(provider.isVisibleWhenAbsent)
        XCTAssertNil(provider.account())
        do {
            _ = try await provider.fetchSnapshot()
            XCTFail("expected needsAuth")
        } catch NotchProviderError.needsAuth {
        } catch {
            XCTFail("expected needsAuth, got \(error)")
        }
    }

    func testCloudPollsUseTheInjectedSession() async throws {
        ProviderFixtureProtocol.install { request in
            XCTAssertEqual(request.url?.absoluteString, "https://ollama.com/api/usage")
            XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer fixture")
            XCTAssertEqual(request.value(forHTTPHeaderField: "X-CodeRim-Test"), "injected")
            return (200, #"{"limits":{"monthly":{"usage":0.25}}}"#)
        }
        defer { ProviderFixtureProtocol.uninstall() }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ProviderFixtureProtocol.self]
        configuration.httpAdditionalHeaders = ["X-CodeRim-Test": "injected"]
        let session = URLSession(configuration: configuration)
        defer { session.invalidateAndCancel() }
        let provider = OllamaNotchProvider(session: session, key: { "fixture" })
        for _ in 0..<2 {
            let snapshot = try await provider.fetchSnapshot()
            XCTAssertEqual(snapshot.headlineID, "monthly")
            XCTAssertEqual(snapshot.windows.first?.usedFraction, 0.25)
        }
    }

    func testAccountAppearsOnceAKeyIsPresent() {
        let provider = OllamaNotchProvider(key: { "sk-ollama" })
        XCTAssertEqual(provider.account()?.source, "Ollama")
    }
}

/// `/api/ps` — what `ollama serve` has resident right now.
final class NotchOllamaLocalTests: XCTestCase {
    private let ps = Data("""
    {"models":[
      {"name":"llama3.1:8b","model":"llama3.1:8b","size":6538219520,"size_vram":6538219520},
      {"name":"qwen2.5-coder:14b","size":9998219520,"size_vram":0},
      {"name":"llama3.1:8b","size":1,"size_vram":1}
    ]}
    """.utf8)

    func testModelsAreDedupedAndSortedWithMemoryInMB() {
        let models = OllamaLocalUsage.models(in: ps)
        XCTAssertEqual(models.map(\.name), ["llama3.1:8b", "qwen2.5-coder:14b"])
        XCTAssertEqual(models[0].megabytes, Int((6538219520.0 / 1_048_576).rounded()))
        // size_vram 0 → falls back to size
        XCTAssertEqual(models[1].megabytes, Int((9998219520.0 / 1_048_576).rounded()))
    }

    func testGarbageOrEmptyIsNoModels() {
        XCTAssertTrue(OllamaLocalUsage.models(in: Data("not json".utf8)).isEmpty)
        XCTAssertTrue(OllamaLocalUsage.models(in: Data(#"{"models":[]}"#.utf8)).isEmpty)
    }

    @MainActor
    func testProviderIsHiddenWithoutADaemon() async {
        // Nothing listening on this port.
        let provider = OllamaLocalProvider(endpoint: URL(string: "http://127.0.0.1:1")!)
        XCTAssertEqual(provider.id, "ollama-local")
        XCTAssertFalse(provider.isVisibleWhenAbsent)
        do {
            _ = try await provider.fetchSnapshot()
            XCTFail("expected needsAuth")
        } catch NotchProviderError.needsAuth {
        } catch {
            XCTFail("expected needsAuth, got \(error)")
        }
    }
}

final class NotchKeychainTests: XCTestCase {
    private let service = "dev.coderim.test-\(UUID().uuidString)"
    private let account = "coderim"

    /// Opt-in, like `CodexAccountSwitchingTests`' keychain round-trip: a test
    /// must never prompt for or touch a real login keychain on CI or another
    /// developer's machine. Uses a unique synthetic service that is deleted
    /// afterwards.
    override func setUpWithError() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["CODERIM_NOTCH_KEYCHAIN_INTEGRATION"] == "1",
                          "Set CODERIM_NOTCH_KEYCHAIN_INTEGRATION=1 to exercise a synthetic Keychain item.")
    }

    override func tearDown() {
        NotchKeychain.delete(service: service, account: account)
        super.tearDown()
    }

    func testStoreReadDelete() {
        XCTAssertNil(NotchKeychain.read(service: service, account: account))

        XCTAssertTrue(NotchKeychain.store("ollama_secret", service: service, account: account))
        XCTAssertEqual(NotchKeychain.read(service: service, account: account), "ollama_secret")

        // Replace in place.
        XCTAssertTrue(NotchKeychain.store("ollama_rotated", service: service, account: account))
        XCTAssertEqual(NotchKeychain.read(service: service, account: account), "ollama_rotated")

        XCTAssertTrue(NotchKeychain.delete(service: service, account: account))
        XCTAssertNil(NotchKeychain.read(service: service, account: account))
        XCTAssertTrue(NotchKeychain.delete(service: service, account: account), "deleting nothing is not an error")
    }

    func testOllamaCredentialsRoundTripsThroughTheStore() {
        // Every call is scoped to this test's unique service, including cleanup.
        // An existing production Ollama key and environment are never touched.
        defer { OllamaCredentials.delete(service: service) }
        XCTAssertNil(OllamaCredentials.load(environment: [:], service: service))
        XCTAssertTrue(OllamaCredentials.store("  ollama_pasted  ", service: service))
        XCTAssertEqual(OllamaCredentials.load(environment: [:], service: service), "ollama_pasted")
        XCTAssertEqual(OllamaCredentials.load(environment: ["OLLAMA_API_KEY": "synthetic-env"],
                                              service: service), "synthetic-env")
        XCTAssertFalse(OllamaCredentials.store("  ", service: service))
        XCTAssertEqual(OllamaCredentials.load(environment: [:], service: service), "ollama_pasted")
        XCTAssertTrue(OllamaCredentials.delete(service: service))
        XCTAssertNil(OllamaCredentials.load(environment: [:], service: service))
    }
}
