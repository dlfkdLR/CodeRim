import Foundation
import XCTest
import CodexBarCore
@testable import CodeRim

/// Real upstream fetch strategies and JS resource loading, with every HTTP request intercepted locally.
@MainActor
final class ExtendedProviderTransportTests: XCTestCase {
    override func setUpWithError() throws {
        // XCTest's main executable belongs to Xcode. Supply the upstream resolver's
        // development fallback inside the dependency checkout, never in Xcode itself.
        let productDirectory = Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
        let name = "CodexBar_CodexBarCore.bundle"
        let source = productDirectory.appendingPathComponent(name)
        var ancestor = productDirectory
        while ancestor.path != "/" {
            let checkout = ancestor.appendingPathComponent("checkouts/CodexBar")
            if FileManager.default.fileExists(atPath: checkout.appendingPathComponent("Package.swift").path) {
                let directory = checkout.appendingPathComponent(".build/debug")
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                let destination = directory.appendingPathComponent(name)
                if !FileManager.default.fileExists(atPath: destination.path) {
                    try FileManager.default.copyItem(at: source, to: destination)
                }
                return
            }
            ancestor.deleteLastPathComponent()
        }
        XCTFail("Unable to locate the isolated SwiftPM dependency checkout for resource tests")
    }

    func testOpenRouterScriptRequestsAndParsesCreditsAndKeyLimit() async throws {
        ProviderFixtureProtocol.install { request in
            XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer fixture-key")
            switch request.url?.path {
            case "/api/v1/credits": return (200, #"{"data":{"total_credits":100,"total_usage":25}}"#)
            case "/api/v1/key": return (200, #"{"data":{"label":"test","limit":100,"limit_remaining":75,"usage":25}}"#)
            default: throw URLError(.unsupportedURL)
            }
        }
        defer { ProviderFixtureProtocol.uninstall() }
        let provider = make(.openrouter)
        let snapshot = try await provider.fetchSnapshot()
        XCTAssertEqual(snapshot.status, .ok)
        XCTAssertTrue(snapshot.windows.contains { $0.usedFraction == 0.25 })
        XCTAssertTrue(snapshot.windows.contains { $0.summary.contains("75") })
    }

    #if CODERIM_RUST_ACCOUNTING
    func testMoonshotSelectsOnlyTheKeyForTheBalanceHost() async throws {
        let descriptor = ProviderDescriptorRegistry.descriptor(for: .moonshot)
        var config = ExtendedProviderConfiguration(providerID: .moonshot)
        config.provider.apiKey = "international-key"
        config.provider.apiKeyRegion = "international"
        config.provider.region = "china"
        config.environment = ["MOONSHOT_API_KEY": "china-key", "MOONSHOT_REGION": "china"]
        let provider = ExtendedNotchProvider(descriptor: descriptor, ownedOnly: true, configuration: { config })
        func balance(_ region: MoonshotRegion, key: String) async throws {
            let received = expectation(description: "Moonshot balance for the selected region")
            ProviderFixtureProtocol.install { request in
                XCTAssertEqual(request.url, region.balanceURL)
                XCTAssertEqual(request.httpMethod, "GET")
                XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer " + key)
                received.fulfill()
                return (200, #"{"code":0,"scode":"ok","status":true,"data":{"available_balance":17,"cash_balance":17,"voucher_balance":0}}"#)
            }
            defer { ProviderFixtureProtocol.uninstall() }
            let snapshot = try await provider.fetchSnapshot()
            XCTAssertEqual(snapshot.status, .ok)
            XCTAssertTrue(snapshot.accountPlan?.contains("17") == true)
            await fulfillment(of: [received], timeout: 1)
        }
        let chinaOwner = try XCTUnwrap(provider.accountIdentity())
        try await balance(.china, key: "china-key")
        config.provider.region = nil
        XCTAssertEqual(provider.accountIdentity(), chinaOwner)
        config.environment["MOONSHOT_API_KEY"] = nil
        XCTAssertNil(provider.accountIdentity())
        ProviderFixtureProtocol.install { _ in
            XCTFail("A key registered elsewhere must not be sent to this host")
            return (401, "{}")
        }
        defer { ProviderFixtureProtocol.uninstall() }
        let missing = try await provider.fetchSnapshot()
        XCTAssertEqual(missing.status, .needsAuth)
        config.provider.region = "international"
        XCTAssertNotEqual(provider.accountIdentity(), chinaOwner)
        try await balance(.international, key: "international-key")
        XCTAssertEqual(config.provider.apiKeyRegion, "international")
    }

    func testRestoredMoonshotKeyRequiresExplicitRegionConfirmation() throws {
        let descriptor = ProviderDescriptorRegistry.descriptor(for: .moonshot)
        var stored = ExtendedProviderConfiguration(providerID: .moonshot)
        stored.provider.apiKey = "restored"
        stored.environment = ["MOONSHOT_REGION": "china"]
        stored.provider.pluginSecrets = ["unrelated": "preserved"]
        func reopen(_ value: ExtendedProviderConfiguration) throws -> ExtendedProviderConfiguration {
            try JSONDecoder().decode(ExtendedProviderConfiguration.self, from: JSONEncoder().encode(value))
        }
        stored = try reopen(stored)
        let originalKey = stored.provider.apiKey
        XCTAssertTrue(stored.hasUnboundMoonshotKey)
        stored.bindEditedMoonshotKey(previousKey: originalKey, confirmingRegion: false)
        XCTAssertNil(MigrationProviderAccess.environment(for: stored, descriptor: descriptor))
        stored.bindEditedMoonshotKey(previousKey: originalKey, confirmingRegion: true)
        stored = try reopen(stored)
        XCTAssertEqual(stored.provider.apiKey, originalKey)
        XCTAssertEqual(stored.provider.apiKeyRegion, "china")
        XCTAssertFalse(stored.hasUnboundMoonshotKey)
        XCTAssertEqual(MigrationProviderAccess.environment(for: stored, descriptor: descriptor)?["MOONSHOT_API_KEY"], originalKey)
        stored.provider.region = "international"
        stored.bindEditedMoonshotKey(previousKey: originalKey, confirmingRegion: true)
        XCTAssertEqual(stored.provider.apiKeyRegion, "china")
        XCTAssertNil(MigrationProviderAccess.environment(for: stored, descriptor: descriptor))
        stored.provider.apiKey = "replacement"
        stored.bindEditedMoonshotKey(previousKey: originalKey, confirmingRegion: false)
        XCTAssertEqual(stored.provider.apiKeyRegion, "international")
        XCTAssertEqual(stored.provider.pluginSecrets?["unrelated"], "preserved")
        XCTAssertEqual(stored.environment, ["MOONSHOT_REGION": "china"])
        stored.provider.apiKey = nil
        stored.bindEditedMoonshotKey(previousKey: "replacement", confirmingRegion: false)
        XCTAssertNil(stored.provider.apiKeyRegion)
    }

    func testEquivalentMoonshotKeyEditsKeepTheOriginalRegion() {
        for originalRegion in [nil, "international"] as [String?] {
            var config = ExtendedProviderConfiguration(providerID: .moonshot)
            config.provider.region = "china"
            config.provider.apiKeyRegion = originalRegion
            config.provider.apiKey = "retained"
            let original = "'retained'"
            XCTAssertTrue(config.moonshotKeyMatches(original))
            config.bindEditedMoonshotKey(previousKey: original, confirmingRegion: false)
            XCTAssertEqual(config.provider.apiKeyRegion, originalRegion)
            XCTAssertNil(MigrationProviderAccess.environment(for: config, descriptor: ProviderDescriptorRegistry.descriptor(for: .moonshot)))
            XCTAssertEqual(config.hasUnboundMoonshotKey, originalRegion == nil)
            config.bindEditedMoonshotKey(previousKey: original, confirmingRegion: true)
            XCTAssertEqual(config.provider.apiKeyRegion, originalRegion ?? "china")
        }
    }

    func testRestoredCrofKeysSelectTheAccountWhoseCreditsAreDisplayed() async throws {
        let descriptor = ProviderDescriptorRegistry.descriptor(for: .crof)
        var config = ExtendedProviderConfiguration(providerID: .crof)
        config.provider.apiKey = "typed-key"
        config.environment = ["CROF_API_KEY": "'primary-key'", "CROFAI_API_KEY": "alternate-key"]
        let provider = ExtendedNotchProvider(descriptor: descriptor, ownedOnly: true, configuration: { config })
        func read(_ key: String, credits: Int) async throws {
            let received = expectation(description: "Crof usage from the selected account")
            ProviderFixtureProtocol.install { request in
                XCTAssertEqual(request.url?.absoluteString, "https://crof.ai/usage_api/")
                XCTAssertEqual(request.httpMethod, "GET")
                XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer " + key)
                received.fulfill()
                return (200, "{\"credits\":\(credits)}")
            }
            defer { ProviderFixtureProtocol.uninstall() }
            let snapshot = try await provider.fetchSnapshot()
            XCTAssertTrue(snapshot.windows.contains { $0.displayValue == "$\(credits).00" })
            await fulfillment(of: [received], timeout: 1)
        }
        let owner = try XCTUnwrap(provider.accountIdentity())
        try await read("primary-key", credits: 31)
        config.environment["CROF_API_KEY"] = "primary-key"
        config.provider.apiKey = "another-typed-key"
        XCTAssertEqual(provider.accountIdentity(), owner)
        config.environment.removeValue(forKey: "CROF_API_KEY")
        XCTAssertNotEqual(provider.accountIdentity(), owner)
        try await read("alternate-key", credits: 53)
        XCTAssertEqual(config.provider.apiKey, "another-typed-key")
        config.provider.apiKey = nil
        config.environment = [:]
        config.provider.pluginSecrets = ["CROFAI_API_KEY": "''", "CROF_API_KEY": "restored-key"]
        try await read("restored-key", credits: 71)
        config.provider.pluginSecrets?["CROF_API_KEY"] = "''"
        XCTAssertNil(provider.accountIdentity())
    }

    func testRestoredCodebuffKeysSendTheEffectiveCredentialAndPreserveTheOtherSlot() async throws {
        let descriptor = ProviderDescriptorRegistry.descriptor(for: .codebuff)
        var config = ExtendedProviderConfiguration(providerID: .codebuff)
        config.environment["CODEBUFF_API_URL"] = "https://fixture.invalid"
        config.provider.apiKey = "typed-key"
        config.environment["CODEBUFF_API_KEY"] = "\"named-key\""
        let provider = ExtendedNotchProvider(descriptor: descriptor, ownedOnly: true, configuration: { config })
        let namedOwner = try XCTUnwrap(provider.accountIdentity())
        func fetch(expectedKey: String) async throws {
            let requestSeen = expectation(description: "Codebuff credit request")
            ProviderFixtureProtocol.install { request in
                XCTAssertEqual(request.url?.host, "fixture.invalid")
                XCTAssertEqual(request.url?.path, "/api/v1/usage")
                XCTAssertEqual(request.httpMethod, "POST")
                XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer " + expectedKey)
                requestSeen.fulfill()
                return (200, #"{"usage":2,"quota":19,"remaining":17}"#)
            }
            defer { ProviderFixtureProtocol.uninstall() }
            let snapshot = try await provider.fetchSnapshot()
            await fulfillment(of: [requestSeen], timeout: 1)
            XCTAssertEqual(snapshot.status, .ok)
            XCTAssertEqual(snapshot.windows.filter { $0.usedFraction != nil }.count, 1)
        }
        try await fetch(expectedKey: "named-key")
        config.provider.apiKey = "\"'new-typed-key'\""
        XCTAssertEqual(provider.accountIdentity(), namedOwner)
        config.environment.removeValue(forKey: "CODEBUFF_API_KEY")
        XCTAssertNotEqual(provider.accountIdentity(), namedOwner)
        try await fetch(expectedKey: "new-typed-key")
        XCTAssertEqual(config.provider.apiKey, "\"'new-typed-key'\"")
    }

    func testSavedEndpointAndProjectSelectTheRequestAndQuotaOwner() async throws {
        let cases: [(CodexBarCore.UsageProvider, String, String, String)] = [
            (.clawrouter, "CLAWROUTER_BASE_URL", "selected.invalid", "/custom/v1/usage"),
            (.sub2api, "SUB2API_BASE_URL", "selected.invalid", "/custom/v1/usage"),
            (.deepgram, "DEEPGRAM_PROJECT_ID", "api.deepgram.com", "/v1/projects/selected-project/usage/breakdown"),
        ]
        for (id, option, host, path) in cases {
            let project = id == .deepgram
            let descriptor = ProviderDescriptorRegistry.descriptor(for: id)
            var stored = ExtendedProviderConfiguration(providerID: id)
            let keyName = try XCTUnwrap(MigrationProviderAccess.api[id.rawValue]?.key)
            stored.provider.apiKey = "\"'fixture-only'\""
            stored.environment[keyName] = "named-fallback"
            stored.environment[option] = project ? "first-fallback" : "https://first.invalid"
            if project { stored.provider.workspaceID = "selected-project" }
            else { stored.provider.enterpriseHost = "https://selected.invalid/custom" }
            let provider = ExtendedNotchProvider(descriptor: descriptor, ownedOnly: true, configuration: { stored })
            let owner = try XCTUnwrap(provider.accountIdentity())
            stored.environment[option] = project ? "second-fallback" : "https://second.invalid"
            XCTAssertEqual(provider.accountIdentity(), owner)

            let routed = expectation(description: "Request for " + id.rawValue)
            ProviderFixtureProtocol.install { request in
                XCTAssertEqual(request.url?.host, host)
                XCTAssertEqual(request.url?.path, path)
                XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), project ? "Token fixture-only" : "Bearer fixture-only")
                routed.fulfill()
                return (401, "{}")
            }
            defer { ProviderFixtureProtocol.uninstall() }
            let snapshot = try await provider.fetchSnapshot()
            XCTAssertFalse(snapshot.hasReading)
            await fulfillment(of: [routed], timeout: 1)
            if project { stored.provider.workspaceID = nil }
            else { stored.provider.enterpriseHost = nil }
            XCTAssertNotEqual(provider.accountIdentity(), owner)

            stored.provider.apiKey = "''"
            XCTAssertEqual(MigrationProviderAccess.environment(for: stored, descriptor: descriptor)?[keyName], "named-fallback")
            XCTAssertEqual(stored.provider.apiKey, "''")
        }
    }

    func testOpenRouterRequestAttributionKeepsTheSelectedQuotaOwner() async throws {
        let descriptor = ProviderDescriptorRegistry.descriptor(for: .openrouter)
        var config = ExtendedProviderConfiguration(providerID: .openrouter)
        config.provider.apiKey = "fixture-selected"
        config.provider.enterpriseHost = "https://selected.invalid/api/v1"
        config.provider.pluginSecrets = ["OPENROUTER_MANAGEMENT_API_KEY": "fixture-manager"]
        config.environment = ["OPENROUTER_API_URL": "https://fallback.invalid/api/v1",
                              "OPENROUTER_MANAGEMENT_API_KEY": "fixture-fallback"]
        let provider = ExtendedNotchProvider(descriptor: descriptor, ownedOnly: true, configuration: { config })
        let owner = try XCTUnwrap(provider.accountIdentity())
        config.environment["OPENROUTER_HTTP_REFERER"] = "https://project.invalid"
        config.environment["OPENROUTER_X_TITLE"] = "Project title"
        XCTAssertEqual(provider.accountIdentity(), owner)

        let credits = expectation(description: "Selected endpoint receives the credits request")
        let key = expectation(description: "Selected endpoint receives the key request")
        let activity = expectation(description: "Official endpoint receives both activity requests")
        activity.expectedFulfillmentCount = 2
        ProviderFixtureProtocol.install { request in
            switch request.url?.path {
            case "/api/v1/credits", "/api/v1/key":
                XCTAssertEqual(request.url?.host, "selected.invalid")
                XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer fixture-selected")
                if request.url?.lastPathComponent == "credits" {
                    XCTAssertEqual(request.value(forHTTPHeaderField: "X-Title"), "Project title")
                    XCTAssertEqual(request.value(forHTTPHeaderField: "HTTP-Referer"), "https://project.invalid")
                    credits.fulfill()
                    return (200, #"{"data":{"total_credits":25,"total_usage":4}}"#)
                }
                key.fulfill()
                return (200, #"{"data":{"limit":12,"usage":4}}"#)
            case "/api/v1/activity":
                XCTAssertEqual(request.url?.host, "openrouter.ai")
                XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer fixture-manager")
                activity.fulfill()
                return (200, #"{"data":[]}"#)
            default:
                XCTFail("Unexpected OpenRouter fixture endpoint")
                throw URLError(.unsupportedURL)
            }
        }
        defer { ProviderFixtureProtocol.uninstall() }
        let reading = try await provider.fetchSnapshot()
        await fulfillment(of: [credits, key, activity], timeout: 1)
        XCTAssertEqual(reading.status, .ok)
        XCTAssertTrue(reading.hasReading)
        XCTAssertEqual(provider.accountIdentity(), owner)
        config.provider.pluginSecrets = nil
        XCTAssertNotEqual(provider.accountIdentity(), owner)
        config.provider.pluginSecrets = ["OPENROUTER_MANAGEMENT_API_KEY": "fixture-manager"]
        config.provider.enterpriseHost = nil
        XCTAssertNotEqual(provider.accountIdentity(), owner)
    }
    #endif

    func testElevenLabsNativeFetcherParsesSubscriptionAndReset() async throws {
        ProviderFixtureProtocol.install { request in
            XCTAssertEqual(request.url?.host, "api.elevenlabs.io")
            XCTAssertEqual(request.value(forHTTPHeaderField: "xi-api-key"), "fixture-key")
            return (200, #"{"tier":"creator","character_count":12500,"character_limit":100000,"can_extend_character_limit":true,"next_character_count_reset_unix":2000000000,"voice_limit":30,"voice_count":3}"#)
        }
        defer { ProviderFixtureProtocol.uninstall() }
        let snapshot = try await make(.elevenlabs).fetchSnapshot()
        XCTAssertEqual(snapshot.status, .ok)
        XCTAssertEqual(snapshot.windows.first?.usedFraction, 0.125)
        XCTAssertEqual(snapshot.windows.first?.resetsAt, Date(timeIntervalSince1970: 2_000_000_000))
    }

    func testLiteLLMUsesConfiguredEndpointAndPreservesUserBudget() async throws {
        ProviderFixtureProtocol.install { request in
            XCTAssertEqual(request.url?.host, "litellm.example.invalid")
            XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer fixture-key")
            switch request.url?.path {
            case "/key/info": return (200, #"{"info":{"user_id":"fixture-user","spend":25,"max_budget":100}}"#)
            case "/user/info": return (200, #"{"user_id":"fixture-user","user_info":{"user_id":"fixture-user","user_email":"test@example.invalid","spend":25,"max_budget":100},"teams":[],"keys":[]}"#)
            default: throw URLError(.unsupportedURL)
            }
        }
        defer { ProviderFixtureProtocol.uninstall() }
        var config = ExtendedProviderConfiguration(providerID: .litellm)
        config.provider.apiKey = "fixture-key"
        config.provider.enterpriseHost = "https://litellm.example.invalid"
        let provider = ExtendedNotchProvider(descriptor: ProviderDescriptorRegistry.descriptor(for: .litellm), configuration: { config })
        let snapshot = try await provider.fetchSnapshot()
        XCTAssertEqual(snapshot.status, .ok)
        XCTAssertTrue(snapshot.windows.contains { $0.usedFraction == 0.25 })
    }

    func testHTTPUnauthorizedDoesNotProduceSuccessfulZeroReading() async throws {
        ProviderFixtureProtocol.install { _ in (401, #"{"error":{"message":"fixture-private-secret"}}"#) }
        defer { ProviderFixtureProtocol.uninstall() }
        do {
            let snapshot = try await make(.openrouter).fetchSnapshot()
            XCTAssertNotEqual(snapshot.status, .ok)
            XCTAssertFalse(snapshot.hasReading)
        } catch {
            XCTAssertFalse(error.localizedDescription.contains("fixture-private-secret"))
        }
    }

    func testFireworksRecoversStaleSlugWithoutUsingConfigWritingStrategy() async throws {
        ProviderFixtureProtocol.install { request in
            switch request.url?.path {
            case "/v1/accounts/old-team/billing/summary": return (404, "{}")
            case "/v1/accounts": return (200, #"{"accounts":[{"name":"accounts/current-team"}]}"#)
            case "/v1/accounts/current-team/billing/summary":
                return (200, #"{"lineItems":[{"totalCost":{"currencyCode":"USD","units":"2","nanos":250000000}}]}"#)
            default: throw URLError(.unsupportedURL)
            }
        }
        defer { ProviderFixtureProtocol.uninstall() }
        var config = ExtendedProviderConfiguration(providerID: .fireworks)
        config.provider.apiKey = "fixture-key"
        config.environment["FIREWORKS_ACCOUNT_SLUG"] = "old-team"
        let provider = ExtendedNotchProvider(descriptor: ProviderDescriptorRegistry.descriptor(for: .fireworks), configuration: { config })
        let snapshot = try await provider.fetchSnapshot()
        XCTAssertEqual(snapshot.status, .ok)
        XCTAssertTrue(snapshot.windows.contains { $0.summary == "2.25 USD" })
        XCTAssertEqual(provider.account()?.source, "api · current-team")
    }

    func testJetBrainsUnknownQuotaDoesNotBecomeFullRemainingAllowance() async throws {
        for json in [#"{"type":"Unknown"}"#, #"{"type":"AI Pro","maximum":"100"}"#,
                     #"{"current":"invalid","maximum":"100"}"#, #"{"current":"0","maximum":"0"}"#] {
            let snapshot = try await jetBrainsSnapshot(quotaJSON: json)
            XCTAssertEqual(snapshot.status, .needsAuth)
            XCTAssertFalse(snapshot.hasReading)
            XCTAssertTrue(snapshot.windows.isEmpty)
        }
    }

    func testJetBrainsValidQuotaIsReadFromRealXML() async throws {
        let snapshot = try await jetBrainsSnapshot(quotaJSON: #"{"type":"AI Pro","current":"25","maximum":"100","tariffQuota":{"available":"75"}}"#)
        XCTAssertEqual(snapshot.status, .ok)
        XCTAssertEqual(snapshot.windows.first?.usedFraction, 0.25)
    }

    func testAllBundledProviderScriptsLoadTheirRealRuntime() throws {
        let product = Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
        let bundle = try XCTUnwrap(Bundle(url: product.appendingPathComponent("CodexBar_CodexBarCore.bundle")))
        let scripts = bundle.paths(forResourcesOfType: "js", inDirectory: nil)
            .map { URL(fileURLWithPath: $0).deletingPathExtension().lastPathComponent }
            .filter { $0 != "provider-plugin-prelude" && !$0.hasPrefix("sucrase-") }
        XCTAssertEqual(Set(scripts), Set(["t3chat", "xai", "sub2api", "venice", "openai", "manus", "crof", "clawrouter", "deepgram", "qoder", "clinepass", "synthetic", "perplexity", "zai", "openrouter", "poe"]))
        for script in scripts {
            let runtime = try ProviderPluginRuntime(bundledPlugin: script)
            XCTAssertFalse(runtime.manifest.id.rawValue.isEmpty, script)
        }
        print("PROVIDER_SCRIPT_RUNTIME_COUNT=\(scripts.count)")
    }

    func testElevenLabsRevokedCredentialsDiscardPreviousUsageAndAccount() async throws {
        let suite = "CodeRim.ProviderTransport.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite); ProviderFixtureProtocol.uninstall() }
        let provider = make(.elevenlabs)
        let store = NotchUsageStore(providers: [provider], archive: UsageArchive(defaults: defaults))
        ProviderFixtureProtocol.install { _ in
            (200, #"{"tier":"creator","character_count":12500,"character_limit":100000,"next_character_count_reset_unix":2000000000}"#)
        }
        await store.refresh()
        XCTAssertEqual(store.snapshots.first?.status, .ok)
        XCTAssertTrue(store.snapshots.first?.hasReading == true)
        XCTAssertNotNil(provider.account())
        ProviderFixtureProtocol.install { _ in (401, #"{"detail":{"status":"invalid_api_key","message":"fixture-private-secret"}}"#) }
        await store.refresh()
        XCTAssertEqual(store.snapshots.first?.status, .needsAuth)
        XCTAssertTrue(store.snapshots.first?.windows.isEmpty == true)
        XCTAssertNil(provider.account())
        ProviderFixtureProtocol.install { _ in (403, #"{"detail":{"status":"missing_permissions","message":"fixture-private-secret"}}"#) }
        await store.refresh()
        guard case .unsupported = store.snapshots.first?.status else { return XCTFail("Required API permissions must be actionable") }
        XCTAssertFalse(store.snapshots.first?.statusMessage?.contains("fixture-private-secret") == true)
    }

    private func jetBrainsSnapshot(quotaJSON: String) async throws -> ProviderSnapshot {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let options = directory.appendingPathComponent("options")
        try FileManager.default.createDirectory(at: options, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let encoded = quotaJSON.replacingOccurrences(of: "\"", with: "&quot;")
        let xml = "<application><component name=\"AIAssistantQuotaManager2\"><option name=\"quotaInfo\" value=\"\(encoded)\" /></component></application>"
        try xml.write(to: options.appendingPathComponent("AIAssistantQuotaManager2.xml"), atomically: true, encoding: .utf8)
        var config = ExtendedProviderConfiguration(providerID: .jetbrains)
        config.environment["IDE_BASE"] = directory.path
        return try await ExtendedNotchProvider(descriptor: ProviderDescriptorRegistry.descriptor(for: .jetbrains),
            configuration: { config }).fetchSnapshot()
    }

    private func make(_ id: CodexBarCore.UsageProvider) -> ExtendedNotchProvider {
        var config = ExtendedProviderConfiguration(providerID: id)
        config.provider.apiKey = "fixture-key"
        config.provider.source = .api
        return ExtendedNotchProvider(descriptor: ProviderDescriptorRegistry.descriptor(for: id), configuration: { config })
    }
}

final class ProviderFixtureProtocol: URLProtocol, @unchecked Sendable {
    typealias Handler = @Sendable (URLRequest) throws -> (Int, String)
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: Handler?

    static func install(_ value: @escaping Handler) {
        lock.withLock { handler = value }
        _ = URLProtocol.registerClass(Self.self)
    }
    static func uninstall() {
        URLProtocol.unregisterClass(Self.self)
        lock.withLock { handler = nil }
    }
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        do {
            guard let handler = Self.lock.withLock({ Self.handler }), let url = request.url else { throw URLError(.cancelled) }
            let (status, json) = try handler(request)
            let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(json.utf8))
            client?.urlProtocolDidFinishLoading(self)
        } catch { client?.urlProtocol(self, didFailWithError: error) }
    }
    override func stopLoading() {}
}
