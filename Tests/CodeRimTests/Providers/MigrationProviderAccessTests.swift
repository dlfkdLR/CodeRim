#if CODERIM_RUST_ACCOUNTING
import CodexBarCore
import XCTest
@testable import CodeRim

@MainActor
final class MigrationProviderAccessTests: XCTestCase {
    func testDisconnectedOpenRouterShowsItsKeyFormAndReleasedGuidance() async throws {
        let provider = ExtendedNotchProvider(descriptor: ProviderDescriptorRegistry.descriptor(for: .openrouter),
            ownedOnly: true, configuration: { .init(providerID: .openrouter) })
        let snapshot = try await provider.fetchSnapshot()
        XCTAssertEqual(snapshot.status, .needsAuth)
        XCTAssertEqual(snapshot.statusMessage, "Sign in to OpenRouter to read your usage")
        guard case .guided(let guide) = provider.signInRoute else { return XCTFail("Missing OpenRouter key form") }
        XCTAssertEqual(guide.action, .settings)
        XCTAssertFalse(guide.importsBrowserSession)
        XCTAssertEqual(guide.note, "Paste your OpenRouter API key in its settings. " +
            "OpenRouter provider: API key credits, rate limits, and daily/weekly/monthly spend.")
    }

    func testScopedGuidanceExplainsRequiredAccountSettings() {
        let cases: [(CodexBarCore.UsageProvider, String, String)] = [
            (.codebuff, "Codebuff", "Paste your Codebuff API key in its settings. " +
                "Codebuff reports your credit balance."),
            (.fireworks, "Fireworks", "Paste your Fireworks API key in its settings. " +
                "Set FIREWORKS_ACCOUNT_SLUG in Additional provider settings to read your 30-day spend."),
            (.zai, "Z.ai", "Paste your GLM Coding Plan API key below (create one at z.ai › API keys).")
        ]
        for (id, name, note) in cases {
            let provider = ExtendedNotchProvider(descriptor: ProviderDescriptorRegistry.descriptor(for: id), ownedOnly: true)
            guard case .guided(let guide) = provider.signInRoute else { return XCTFail("Missing key form for \(id)") }
            XCTAssertEqual(guide.action, .settings)
            XCTAssertEqual(guide.name, name)
            XCTAssertEqual(guide.note, note)
            XCTAssertFalse(guide.importsBrowserSession)
        }
    }

    func testSavedRolesEndpointsAndBillingConsent() async throws {
        func scoped(_ id: CodexBarCore.UsageProvider, _ update: (inout ExtendedProviderConfiguration) -> Void) -> [String: String]? {
            var config = ExtendedProviderConfiguration(providerID: id)
            update(&config)
            return MigrationProviderAccess.environment(for: config, descriptor: ProviderDescriptorRegistry.descriptor(for: id))
        }
        XCTAssertEqual(scoped(.openai) { $0.environment["OPENAI_API_KEY"] = " ordinary " }, ["OPENAI_API_KEY": "ordinary"])
        XCTAssertEqual(scoped(.openai) {
            $0.environment = ["OPENAI_API_KEY": "ordinary", "OPENAI_ADMIN_KEY": "previous"]
            $0.provider.apiKey = "current"
            $0.provider.workspaceID = "project"
        }, ["OPENAI_ADMIN_KEY": "current", "OPENAI_PROJECT_ID": "project"])
        XCTAssertEqual(scoped(.azureopenai) {
            $0.provider.apiKey = "owned"
            $0.provider.enterpriseHost = "https://synthetic.example.invalid"
            $0.provider.workspaceID = "deployment"
        }, ["AZURE_OPENAI_API_KEY": "owned", "AZURE_OPENAI_ENDPOINT": "https://synthetic.example.invalid",
            "AZURE_OPENAI_DEPLOYMENT_NAME": "deployment"])
        XCTAssertNil(scoped(.bedrock) { $0.provider.apiKey = "id"; $0.environment["AWS_PROFILE"] = "ignored" })
        XCTAssertEqual(scoped(.bedrock) {
            $0.provider.apiKey = "id"; $0.provider.secretKey = "secret"; $0.provider.region = "fixture-region"
            $0.environment = ["AWS_PROFILE": "ignored", "AWS_SESSION_TOKEN": "session", "AWS_REGION": "previous-region"]
        }, ["AWS_ACCESS_KEY_ID": "id", "AWS_SECRET_ACCESS_KEY": "secret", "AWS_SESSION_TOKEN": "session",
            "AWS_REGION": "fixture-region", "CODEXBAR_BEDROCK_AUTH_MODE": "keys"])
        XCTAssertNil(scoped(.doubao) { $0.provider.apiKey = "AKLT-fixture" })
        XCTAssertEqual(scoped(.doubao) {
            $0.provider.apiKey = "AKLT-fixture"; $0.provider.secretKey = "signed"; $0.provider.region = "region"
        }, ["VOLCENGINE_ACCESS_KEY_ID": "AKLT-fixture", "VOLCENGINE_SECRET_ACCESS_KEY": "signed", "VOLCENGINE_REGION": "region"])
        XCTAssertEqual(scoped(.wayfinder) {
            $0.environment = ["WAYFINDER_GATEWAY_URL": "http://localhost:8080", "HOME": "/ignored"]
        }, ["WAYFINDER_GATEWAY_URL": "http://localhost:8080"])
        var alias = ExtendedProviderConfiguration(providerID: .deepseek)
        alias.environment["DEEPSEEK_KEY"] = "legacy-env"
        alias.provider.pluginSecrets = ["DEEPSEEK_API_KEY": "legacy-plugin"]
        XCTAssertEqual(MigrationProviderAccess.savedAPIKey(alias, for: .deepseek), "legacy-env")
        MigrationProviderAccess.setAPIKey("new", in: &alias, for: .deepseek)
        XCTAssertEqual(MigrationProviderAccess.savedAPIKey(alias, for: .deepseek), "new")
        MigrationProviderAccess.setAPIKey("", in: &alias, for: .deepseek)
        XCTAssertNil(MigrationProviderAccess.environment(for: alias, descriptor: ProviderDescriptorRegistry.descriptor(for: .deepseek)))
        for id: CodexBarCore.UsageProvider in [.azureopenai, .bedrock, .doubao] {
            let descriptor = ProviderDescriptorRegistry.descriptor(for: id)
            let provider = ExtendedNotchProvider(descriptor: descriptor, ownedOnly: true,
                configuration: { .init(providerID: id) })
            let snapshot = try await provider.fetchSnapshot()
            guard case .unsupported(let message) = snapshot.status else { return XCTFail("Missing billing consent") }
            XCTAssertTrue(message.contains("Enable billed requests"))
        }
    }

    func testRestoredEndpointProjectAndRegionKeepTheirPublicPriority() {
        for (id, option): (CodexBarCore.UsageProvider, String) in [
            (.openai, "OPENAI_PROJECT_ID"), (.azureopenai, "AZURE_OPENAI_ENDPOINT"),
            (.azureopenai, "AZURE_OPENAI_DEPLOYMENT_NAME"), (.litellm, "LITELLM_BASE_URL"),
            (.llmproxy, "LLM_PROXY_BASE_URL"), (.xai, "XAI_TEAM_ID"), (.kimi, "KIMI_CODE_BASE_URL"),
            (.bedrock, "AWS_REGION"),
        ] {
            let descriptor = ProviderDescriptorRegistry.descriptor(for: id)
            var stored = ExtendedProviderConfiguration(providerID: id)
            stored.provider.apiKey = "fixture-key"
            stored.provider.secretKey = "fixture-secret"
            stored.environment[option] = "named-option"
            stored.provider.workspaceID = "selected-project"
            stored.provider.enterpriseHost = "https://selected.invalid"
            stored.provider.region = "us-east-1"
            let publicFields = stored.fetchEnvironment(base: [:])
            XCTAssertNotEqual(publicFields[option], "named-option")
            XCTAssertEqual(MigrationProviderAccess.environment(for: stored, descriptor: descriptor)?[option],
                           publicFields[option], option)
            stored.provider.workspaceID = "  "
            stored.provider.enterpriseHost = "  "
            stored.provider.region = "  "
            XCTAssertEqual(MigrationProviderAccess.environment(for: stored, descriptor: descriptor)?[option],
                           "named-option", option)
        }
        var groq = ExtendedProviderConfiguration(providerID: .groq)
        groq.provider.apiKey = "fixture"
        groq.environment["GROQ_API_URL"] = "https://prior-migration.invalid"
        let d = ProviderDescriptorRegistry.descriptor(for: .groq)
        XCTAssertNil(groq.fetchEnvironment(base: [:])["GROQ_API_URL"])
        XCTAssertNil(MigrationProviderAccess.environment(for: groq, descriptor: d)?["GROQ_API_URL"])
        XCTAssertEqual(groq.environment["GROQ_API_URL"], "https://prior-migration.invalid")
    }

    func testBedrockSigningSecretFallsBackOnlyWhenTheTypedSlotIsEmpty() throws {
        let d = ProviderDescriptorRegistry.descriptor(for: .bedrock)
        var saved = ExtendedProviderConfiguration(providerID: .bedrock)
        saved.provider.apiKey = "fixture-access"
        saved.environment["AWS_SECRET_ACCESS_KEY"] = "fixture-named-secret"
        for typed in [nil, "", " \t", "''", " \n "] as [String?] {
            saved.provider.secretKey = typed
            let request = try XCTUnwrap(MigrationProviderAccess.environment(for: saved, descriptor: d))
            XCTAssertEqual(BedrockSettingsReader.secretAccessKey(environment: request), "fixture-named-secret")
            XCTAssertEqual(saved.provider.secretKey, typed)
        }
        saved.provider.secretKey = "'fixture-typed-secret'"
        let request = try XCTUnwrap(MigrationProviderAccess.environment(for: saved, descriptor: d))
        XCTAssertEqual(BedrockSettingsReader.secretAccessKey(environment: request), "fixture-typed-secret")
        XCTAssertEqual(saved.environment["AWS_SECRET_ACCESS_KEY"], "fixture-named-secret")
        saved.provider.secretKey = nil
        saved.environment["AWS_SECRET_ACCESS_KEY"] = "''"
        XCTAssertNil(MigrationProviderAccess.environment(for: saved, descriptor: d))
    }

    func testBedrockDefaultRegionOnlyChangesTheOwnerWhenItAffectsRequests() throws {
        let descriptor = ProviderDescriptorRegistry.descriptor(for: .bedrock)
        var stored = ExtendedProviderConfiguration(providerID: .bedrock)
        stored.provider.apiKey = "fixture-access"
        stored.provider.secretKey = "fixture-secret"
        let provider = ExtendedNotchProvider(descriptor: descriptor, ownedOnly: true, configuration: { stored })
        let defaultOwner = try XCTUnwrap(provider.accountIdentity())
        stored.environment["AWS_DEFAULT_REGION"] = "us-east-1"
        XCTAssertEqual(provider.accountIdentity(), defaultOwner)
        stored.environment["AWS_DEFAULT_REGION"] = "eu-west-1"
        let fallbackOwner = try XCTUnwrap(provider.accountIdentity())
        XCTAssertNotEqual(fallbackOwner, defaultOwner)
        XCTAssertEqual(MigrationProviderAccess.environment(for: stored, descriptor: descriptor)?["AWS_REGION"], "eu-west-1")
        stored.environment["AWS_REGION"] = "eu-west-1"
        XCTAssertEqual(provider.accountIdentity(), fallbackOwner)
        stored.environment["AWS_DEFAULT_REGION"] = "us-west-2"
        XCTAssertEqual(provider.accountIdentity(), fallbackOwner)
        stored.provider.region = "us-east-2"
        XCTAssertEqual(MigrationProviderAccess.environment(for: stored, descriptor: descriptor)?["AWS_REGION"], "us-east-2")
        XCTAssertNotEqual(provider.accountIdentity(), fallbackOwner)
    }

    func testEveryProviderRequiresItsReviewedSourceAndNeverUsesOldDiscoverySettings() async throws {
        for descriptor in ProviderDescriptorRegistry.all {
            var config = ExtendedProviderConfiguration(providerID: descriptor.id)
            config.provider.cookieHeader = "synthetic-ignored"
            config.provider.cookieSource = .auto
            config.environment["CODEXBAR_CONFIG"] = "/fixture/no-config"
            config.environment["HOME"] = "/fixture/no-home"
            if MigrationProviderAccess.officialCLI(descriptor.id) != nil || descriptor.id == .wayfinder {
                XCTAssertEqual(MigrationProviderAccess.environment(for: config, descriptor: descriptor), [:])
                continue
            }
            XCTAssertNil(MigrationProviderAccess.environment(for: config, descriptor: descriptor))
            if descriptor.id == .bedrock {
                config.environment["AWS_PROFILE"] = "fixture-external-profile"
                config.provider.secretKey = "owned-secret"
            }
            guard let mode = MigrationProviderAccess.api[descriptor.id.rawValue] else {
                let provider = ExtendedNotchProvider(descriptor: descriptor, ownedOnly: true, configuration: {
                    XCTFail("Unexpected configuration read for \(descriptor.id.rawValue)")
                    return config
                })
                let snapshot = try await provider.fetchSnapshot()
                XCTAssertEqual(snapshot.status, .unsupported(MigrationProviderAccess.unavailable))
                continue
            }
            for name in MigrationProviderAccess.keyAliases[descriptor.id.rawValue] ?? [] {
                config.environment[name] = " synthetic-alias "
                XCTAssertEqual(MigrationProviderAccess.environment(for: config, descriptor: descriptor)?[mode.key], "synthetic-alias")
                config.environment.removeValue(forKey: name)
            }
            config.environment[mode.key] = " synthetic-env-key "
            for key in MigrationProviderAccess.options[descriptor.id.rawValue] ?? [] { config.environment[key] = "synthetic-option" }
            var env = try XCTUnwrap(MigrationProviderAccess.environment(for: config, descriptor: descriptor))
            XCTAssertEqual(env[mode.key], "synthetic-env-key")
            XCTAssertNil(env["CODEXBAR_CONFIG"])
            XCTAssertNil(env["HOME"])
            config.provider.apiKey = " synthetic-saved-key "
            env = try XCTUnwrap(MigrationProviderAccess.environment(for: config, descriptor: descriptor))
            // An imported Moonshot key without its region cannot override a regional named key.
            let prefersNamedKey = [.codebuff, .crof, .moonshot].contains(descriptor.id)
            XCTAssertEqual(env[mode.key], prefersNamedKey ? "synthetic-env-key" : "synthetic-saved-key", descriptor.id.rawValue)
            if [.fireworks, .xai, .poe, .codebuff].contains(descriptor.id) { continue }
            let browser = BrowserDetection()
            let context = ProviderFetchContext(runtime: .app, sourceMode: .api, includeCredits: true,
                includeOptionalUsage: false, webTimeout: 1, webDebugDumpHTML: false, verbose: false,
                env: env, settings: nil, fetcher: UsageFetcher(environment: env),
                claudeFetcher: ClaudeUsageFetcher(browserDetection: browser, environment: env), browserDetection: browser)
            let strategies = await descriptor.fetchPlan.pipeline.resolveStrategies(context)
            XCTAssertTrue(strategies.contains { $0.id == mode.strategy && $0.kind == .apiToken },
                          "Missing reviewed API strategy for \(descriptor.id.rawValue)")
        }
    }
}
#endif
