import Foundation
import Security
#if canImport(FoundationXML)
import FoundationXML
#endif
import CodexBarCore

@MainActor
final class ExtendedNotchProvider: NotchProvider {
    typealias Fetch = @Sendable (ProviderDescriptor, ProviderFetchContext) async throws -> ProviderFetchResult
    let descriptor: ProviderDescriptor
    private let ownedOnly: Bool
    private let fetch: Fetch
    private let configuration: () throws -> ExtendedProviderConfiguration
    private var currentAccount: ProviderAccount?
    private var revision = UUID()
    /// Which upstream strategy produced the last reading, e.g. `antigravity.offline`.
    private(set) var lastStrategyID: String?
    static let cacheService = "dev.codexmeter.provider-cache"

    init(descriptor: ProviderDescriptor, ownedOnly: Bool = false,
         configuration: (() throws -> ExtendedProviderConfiguration)? = nil,
         fetch: @escaping Fetch = { descriptor, context in try await ExtendedNotchProvider.fetchUpstream(descriptor, context: context) }) {
        self.ownedOnly = ownedOnly
        self.descriptor = descriptor
        self.configuration = configuration ?? { try ExtendedProviderConfigurationStore.load(descriptor, interactive: ProviderInteractionContext.current == .userInitiated) }
        self.fetch = fetch
    }

    var id: String { ExtendedProviderCatalog.localID(descriptor.id) }
    var displayName: String { descriptor.metadata.displayName }
    var requiresVerifiedArchiveOwner: Bool { ownedOnly }
    var glyph: ProviderGlyph { NotchProviderCatalog.glyph(for: id) }
    var isVisibleWhenAbsent: Bool { !ownedOnly || !ExtendedProviderCatalog.nativeIDs.contains(id) }
    var signInRoute: SignInRoute {
        #if CODERIM_RUST_ACCOUNTING
        if ownedOnly { return MigrationProviderAccess.route(for: descriptor) }
        #endif
        return ExtendedProviderCatalog.signInRoute(for: descriptor, displayName: displayName)
    }
    func account() -> ProviderAccount? { currentAccount }
    /// The account the last read reported, where the service names one.
    func accountIdentity() -> String? {
        #if CODERIM_RUST_ACCOUNTING
        if ownedOnly {
            guard MigrationProviderAccess.supports(descriptor.id) else { return nil }
            if MigrationProviderAccess.officialCLI(descriptor.id) != nil || descriptor.id == .wayfinder { return nil }
            guard let config = try? configuration(), let env = MigrationProviderAccess.environment(for: config, descriptor: descriptor)
            else { return nil }
            let keyName = MigrationProviderAccess.api[descriptor.id.rawValue]?.key
            let primary = switch descriptor.id {
            case .crof: CrofSettingsReader.apiKey(environment: env)
            case .moonshot: MoonshotSettingsReader.apiKey(environment: env)
            default: keyName.flatMap { env[$0] }
            }
            let scope = env.sorted { $0.key < $1.key }.compactMap { name, value -> String? in
                // Attribution headers on the credits request do not change its account.
                if descriptor.id == .moonshot && name == MoonshotSettingsReader.regionEnvironmentKey { return nil }
                if name == OpenRouterSettingsReader.clientTitleEnvironmentKey ||
                    name == OpenRouterSettingsReader.httpRefererEnvironmentKey { return nil }
                return name == keyName && primary != nil ? nil : "\(name.utf8.count):\(name)\(value.utf8.count):\(value)"
            }.joined()
            // Equivalent spellings or storage slots on the same host share a history.
            let region: String
            if descriptor.id == .moonshot {
                let effective = MoonshotSettingsReader.region(environment: env)
                region = effective == .international ? "" : effective.rawValue
            } else {
                region = config.provider.region ?? ""
            }
            return AccountIdentity.fingerprint(id, primary ?? "", scope, region)
        }
        #endif
        return currentAccount?.label.map { AccountIdentity.fingerprint(descriptor.id.rawValue, $0.lowercased()) }
    }
    func forgetCachedCredential() {
        revision = UUID()
        currentAccount = nil
        if ownedOnly { return }
        // The dependency's default cache belongs to CodexBar, not this app.
        KeychainCacheStore.withServiceOverrideForTesting(Self.cacheService) {
            if [.deepseek, .minimax, .factory].contains(descriptor.id) {
                // CookieHeaderCache's legacy file belongs to CodexBar, even under a service override.
                if case let .found(keys) = KeychainCacheStore.keysResult(category: "cookie") {
                    for key in keys where key.identifier == descriptor.id.rawValue || key.identifier.hasPrefix(descriptor.id.rawValue + ".") {
                        _ = KeychainCacheStore.clearResult(key: key)
                    }
                }
            } else { _ = CookieHeaderCache.clearAllScopes(provider: descriptor.id) }
        }
    }

    func fetchSnapshot() async throws -> ProviderSnapshot {
        let version = revision
        #if CODERIM_RUST_ACCOUNTING
        if ownedOnly, !MigrationProviderAccess.supports(descriptor.id) {
            return empty(.unsupported(MigrationProviderAccess.unavailable))
        }
        #endif
        let config: ExtendedProviderConfiguration
        do {
            #if CODERIM_RUST_ACCOUNTING
            config = ownedOnly && descriptor.id == .augment ? .init(providerID: .augment) : try configuration()
            #else
            config = try configuration()
            #endif
        }
        catch let error as ExtendedProviderConfigurationStore.StoreError {
            if error.status == errSecInteractionNotAllowed || error.status == errSecAuthFailed || error.status == errSecUserCanceled {
                throw NotchProviderError.accessDenied
            }
            return empty(.error("Provider settings could not be loaded from Keychain. Open provider settings and try again."))
        } catch {
            return empty(.error("Provider settings could not be decoded. Open provider settings and save them again."))
        }
        if let notice = ExtendedProviderConfiguration.billableNotice(for: descriptor.id), !config.allowBillableRequests {
            return empty(.unsupported("Enable billed requests in this provider's settings. " + notice))
        }
        #if CODERIM_RUST_ACCOUNTING
        if ownedOnly { return try await ownedSnapshot(config, version: version) }
        #endif
        let environment = config.fetchEnvironment(base: ProcessInfo.processInfo.environment)
        // Upstream discovery persists to CodexBar's config. Require an explicit account here.
        if descriptor.id == .fireworks, environment["FIREWORKS_ACCOUNT_SLUG"]?.isEmpty != false {
            return empty(.unsupported("Set FIREWORKS_ACCOUNT_SLUG in Additional provider settings, then save."))
        }
        let browser = BrowserDetection()
        let context = ProviderFetchContext(runtime: .app, sourceMode: config.sourceMode(environment: environment),
            includeCredits: true, includeOptionalUsage: descriptor.id != .deepseek || config.provider.cookieSource == .auto, webTimeout: 20, webDebugDumpHTML: false, verbose: false,
            env: environment, settings: config.settings(environment: environment), fetcher: UsageFetcher(environment: environment),
            claudeFetcher: ClaudeUsageFetcher(browserDetection: browser, environment: environment),
            browserDetection: browser,
            providerManualTokenUpdater: { [weak self] provider, token in
                await self?.persistRecoveredToken(token, provider: provider, version: version)
            })
        do {
            let result = try await KeychainCacheStore.withServiceOverrideForTesting(Self.cacheService) {
                try await StepFunPasswordRecovery.$cacheCommit.withValue({ [weak self] token in
                    await self?.cacheStepFunSession(token, version: version)
                }) {
                    try await SafeBrowserProviderFetch.$automaticAllowed.withValue(config.provider.cookieSource == .auto) {
                        try await SafeBrowserProviderFetch.$cacheRead.withValue({ [weak self] in
                            await self?.browserSessionCache(version: version)
                        }) {
                            try await SafeBrowserProviderFetch.$cacheCommit.withValue({ [weak self] expected, value in
                                await self?.cacheBrowserSession(value, expected: expected, version: version) ?? false
                            }) { try await fetch(descriptor, context) }
                        }
                    }
                }
            }
            try Task.checkCancellation()
            guard revision == version else { throw CancellationError() }
            lastStrategyID = result.strategyID
            currentAccount = ProviderAccount(label: result.usage.accountEmail(for: descriptor.id),
                plan: result.usage.loginMethod(for: descriptor.id), source: result.sourceLabel,
                manageURL: descriptor.metadata.dashboardURL.flatMap(URL.init(string:)))
            return Self.snapshot(result, descriptor: descriptor)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            guard revision == version else { throw CancellationError() }
            try Task.checkCancellation()
            // Only typed failures establish authentication or permission state.
            if let status = ExtendedProviderFailureClassifier.status(for: error, provider: displayName) {
                return empty(status)
            }
            // Some upstream native errors discard the HTTP status into arbitrary text.
            // Never keep an old successful quota after a failure that may be a revoked key.
            return empty(.error(Self.safeError(error, provider: displayName)))
        }
    }

    #if CODERIM_RUST_ACCOUNTING
    private func ownedSnapshot(_ config: ExtendedProviderConfiguration, version: UUID) async throws -> ProviderSnapshot {
        guard let environment = MigrationProviderAccess.environment(for: config, descriptor: descriptor) else {
            return empty(.needsAuth)
        }
        if descriptor.id == .fireworks, environment["FIREWORKS_ACCOUNT_SLUG"]?.isEmpty != false {
            return empty(.unsupported("Set FIREWORKS_ACCOUNT_SLUG in Additional provider settings, then save."))
        }
        let requestEnvironment = MigrationProviderAccess.officialCLI(descriptor.id) == nil ? environment : OfficialUsageCLI.environment()
        let browser = BrowserDetection()
        var direct = ExtendedProviderConfiguration(providerID: descriptor.id)
        direct.provider.apiKey = config.provider.apiKey
        direct.provider.region = config.provider.region
        direct.provider.cookieSource = .off
        let context = ProviderFetchContext(runtime: .app, sourceMode: MigrationProviderAccess.officialCLI(descriptor.id) == nil ? .api : .cli,
            includeCredits: true, includeOptionalUsage: false, webTimeout: 20, webDebugDumpHTML: false, verbose: false,
            env: requestEnvironment, settings: direct.settings(environment: environment), fetcher: UsageFetcher(environment: requestEnvironment),
            claudeFetcher: ClaudeUsageFetcher(browserDetection: browser, environment: requestEnvironment), browserDetection: browser)
        do {
            let result = try await MigrationProviderAccess.fetch(descriptor, context: context)
            try Task.checkCancellation()
            guard revision == version else { throw CancellationError() }
            lastStrategyID = result.strategyID
            currentAccount = ProviderAccount(label: result.usage.accountEmail(for: descriptor.id),
                plan: result.usage.loginMethod(for: descriptor.id), source: "CodeRim connection",
                manageURL: descriptor.metadata.dashboardURL.flatMap(URL.init(string:)))
            return Self.snapshot(result, descriptor: descriptor)
        } catch is CancellationError { throw CancellationError() }
        catch {
            guard revision == version else { throw CancellationError() }
            try Task.checkCancellation()
            return empty(ExtendedProviderFailureClassifier.status(for: error, provider: displayName)
                ?? .error(Self.safeError(error, provider: displayName)))
        }
    }
    #endif

    nonisolated static func fetchUpstream(_ descriptor: ProviderDescriptor, context: ProviderFetchContext) async throws -> ProviderFetchResult {
        if [.deepseek, .minimax, .factory].contains(descriptor.id) { return try await SafeBrowserProviderFetch.fetch(descriptor, context: context) }
        if descriptor.id == .stepfun { return try await StepFunPasswordRecovery.fetch(descriptor, context: context) }
        if descriptor.id == .xai || descriptor.id == .poe {
            return try await SharedScriptProvider.fetch(descriptor.id, environment: context.env)
        }
        if descriptor.id == .jetbrains {
            let local = try Self.validatedJetBrainsQuota(settings: context.settings)
            // An IDE without an activated quota writes {type: "Unknown"}. The upstream
            // percentage helper turns its missing maximum into 0% used / 100% left.
            guard local.quotaInfo.maximum.isFinite, local.quotaInfo.maximum > 0,
                  local.quotaInfo.used.isFinite else {
                throw ProviderFetchClassifiedError(kind: .missingCredential,
                    message: "JetBrains AI has not reported a valid quota. Sign in and activate AI in the IDE.")
            }
            return ProviderFetchResult(usage: try local.toUsageSnapshot(), credits: nil, dashboard: nil,
                sourceLabel: "local", strategyID: "jetbrains.local", strategyKind: .localProbe)
        }
        guard descriptor.id == .fireworks else { return try await descriptor.fetch(context: context) }
        // The registry strategy writes discovered slugs into CodexBar's config, including
        // after a configured slug returns 404. Use its public read-only fetcher instead.
        guard let key = FireworksSettingsReader.apiKey(environment: context.env) else {
            throw FireworksUsageError.missingCredentials
        }
        let usage = try await FireworksUsageFetcher.fetchUsage(apiKey: key,
            accountSlug: FireworksSettingsReader.accountSlug(environment: context.env))
        return ProviderFetchResult(usage: usage.toUsageSnapshot(), credits: nil, dashboard: nil,
            sourceLabel: "api · " + usage.accountSlug, strategyID: "fireworks.api", strategyKind: .apiToken)
    }

    nonisolated private static func validatedJetBrainsQuota(settings: ProviderSettingsSnapshot?) throws -> JetBrainsStatusSnapshot {
        let custom = settings?.jetbrainsIDEBasePath?.trimmingCharacters(in: .whitespacesAndNewlines)
        let ide = custom?.isEmpty != false ? JetBrainsIDEDetector.detectLatestIDE() : nil
        let path = custom.flatMap { $0.isEmpty ? nil : JetBrainsIDEDetector.quotaFilePath(for: ($0 as NSString).expandingTildeInPath) }
            ?? ide?.quotaFilePath
        guard let path else { throw JetBrainsStatusProbeError.noIDEDetected }
        let data = try Data(contentsOf: URL(fileURLWithPath: path))
        let document = try XMLDocument(data: data, options: .nodeLoadExternalEntitiesNever)
        let raw = try document.nodes(forXPath: "//component[@name='AIAssistantQuotaManager2']/option[@name='quotaInfo']/@value").first?.stringValue
        let object = raw.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any] }
        // Validate the original fields before the upstream parser defaults missing values to zero.
        guard let current = object?["current"] as? String, let used = Double(current), used.isFinite, used >= 0,
              let maximum = object?["maximum"] as? String, let total = Double(maximum), total.isFinite, total > 0 else {
            throw ProviderFetchClassifiedError(kind: .missingCredential,
                message: "JetBrains AI has not reported a valid quota. Sign in and activate AI in the IDE.")
        }
        return try JetBrainsStatusProbe.parseXMLData(data, detectedIDE: ide)
    }

    private func browserSessionCache(version: UUID) -> String? {
        guard revision == version, [.deepseek, .minimax, .factory].contains(descriptor.id) else { return nil }
        if case let .found(entry) = KeychainCacheStore.load(key: .cookie(provider: descriptor.id.instanceID), as: CookieHeaderCacheEntry.self) {
            return entry.cookieHeader
        }
        return nil
    }

    private func cacheBrowserSession(_ value: String, expected: String?, version: UUID) -> Bool {
        guard revision == version, descriptor.id == .factory,
              browserSessionCache(version: version) == expected else { return false }
        // MainActor check + store is one turn. Rotation retains the original account/revision;
        // explicit clear/settings invalidation cannot be undone by a late refresh response.
        return KeychainCacheStore.storeResult(key: .cookie(provider: descriptor.id.instanceID),
            entry: CookieHeaderCacheEntry(cookieHeader: value, storedAt: Date(), sourceLabel: "browser session"))
    }

    private func cacheStepFunSession(_ token: String, version: UUID) {
        guard revision == version, descriptor.id == .stepfun else { return }
        // The version check and cache commit share this MainActor turn. Settings
        // invalidation cannot clear the account between them and then be undone.
        CookieHeaderCache.store(provider: .stepfun, cookieHeader: token, sourceLabel: "login")
    }

    private func persistRecoveredToken(_ token: String, provider: CodexBarCore.UsageProvider, version: UUID) {
        guard revision == version, provider == descriptor.id,
              var value = try? configuration() else { return }
        value.provider.cookieHeader = token
        value.provider.cookieSource = .manual
        // Failure to persist never turns a successful fetch into a fabricated saved configuration.
        try? ExtendedProviderConfigurationStore.save(value)
    }

    private func empty(_ status: ProviderStatus) -> ProviderSnapshot {
        currentAccount = nil
        return ProviderSnapshot(id: id, displayName: displayName, glyph: glyph, fidelity: .official, status: status, windows: [])
    }

    static func safeError(_ error: Error, provider: String) -> String {
        if error is ProviderFetchError { return "\(provider) needs a configured account or supported local tool. Open provider settings for connection instructions." }
        if let classified = error as? ProviderFetchClassifiedError {
            switch classified.kind {
            case .rateLimited: return "\(provider) is limiting requests right now. CodeRim tries again on the next refresh."
            case .providerUnavailable: return "\(provider) is temporarily unavailable. CodeRim tries again on the next refresh."
            case .networkFailure: return "\(provider) could not be reached. Check your internet connection; CodeRim tries again on the next refresh."
            case .parseFailure: return "\(provider) answered in a form CodeRim could not read. Try refreshing; if it continues, the service may have changed."
            default: return "\(provider) returned an error. Check the account and connection settings, then refresh."
            }
        }
        let value = error as NSError
        if value.domain == NSURLErrorDomain { return Self.networkMessage(code: value.code, provider: provider) }
        return "\(provider) could not return usage. Check the configured credentials, required plan, and provider documentation."
    }

    /// Plain words for the network failures people actually meet, instead of a bare error number.
    static func networkMessage(code: Int, provider: String) -> String {
        switch code {
        case NSURLErrorNotConnectedToInternet, NSURLErrorDataNotAllowed, NSURLErrorInternationalRoamingOff:
            return "This Mac is offline, so \(provider) could not be reached. CodeRim tries again when you are back online."
        case NSURLErrorTimedOut:
            return "\(provider) took too long to answer. CodeRim tries again on the next refresh."
        case NSURLErrorCannotFindHost, NSURLErrorDNSLookupFailed:
            return "\(provider)'s server could not be found. Check your internet connection or DNS, then refresh."
        case NSURLErrorSecureConnectionFailed, NSURLErrorServerCertificateUntrusted, NSURLErrorServerCertificateHasBadDate,
             NSURLErrorServerCertificateNotYetValid, NSURLErrorServerCertificateHasUnknownRoot, NSURLErrorClientCertificateRejected:
            return "A secure connection to \(provider) could not be made. A proxy or security software may be intercepting it."
        case NSURLErrorNetworkConnectionLost, NSURLErrorCannotConnectToHost:
            return "The connection to \(provider) dropped. CodeRim tries again on the next refresh."
        default:
            return "\(provider) could not be reached. Check your internet connection, then refresh."
        }
    }

    /// Native percentage renderers use integer text. Keep overflow and invalid ratios textual.
    private static func displayableFraction(_ value: Double) -> Double? {
        guard value.isFinite, value >= 0, value * 100 < Double(Int.max) / 2 else { return nil }
        return value
    }

    static func snapshot(_ result: ProviderFetchResult, descriptor: ProviderDescriptor) -> ProviderSnapshot {
        let usage = result.usage
        var windows: [LimitWindow] = []
        func append(_ window: RateWindow?, id: String, label: String, known: Bool = true) {
            guard let window, !window.isSyntheticPlaceholder else { return }
            let fraction = known && window.usedPercent.isFinite && window.usedPercent >= 0 && window.usedPercent < Double(Int.max) / 2 ? window.usedPercent / 100 : nil
            // Several token plans supply exact counts only in the window detail.
            // Keep those words as reported; a percentage cannot reconstruct tokens.
            let tokenDetail = window.resetDescription.flatMap { text in
                if descriptor.id == .longcat { return text }
                return text.range(of: #"(?i)\b(?:tokens?|[mk]?tok)\b"#, options: .regularExpression) != nil
                    && text.rangeOfCharacter(from: .decimalDigits) != nil ? text : nil
            }
            guard fraction != nil || window.resetsAt != nil || tokenDetail != nil else { return }
            windows.append(LimitWindow(id: id, label: label, usedFraction: fraction,
                resetsAt: window.resetsAt, duration: window.windowMinutes.map { Double($0) * 60 },
                displayValue: tokenDetail))
        }
        let labels = descriptor.presentation.rateWindowLabels(metadata: descriptor.metadata, snapshot: usage)
        // Balance-only providers sometimes synthesize a full/empty primary lane. Never turn that into a quota.
        let bobSummary = usage.primary?.resetDescription ?? ""
        let bobUnknownLimit = descriptor.id == .ibmbob
            && (!bobSummary.contains(" / ")
                || bobSummary.range(of: #"/\s*0(?:\.0+)?\s+Bobcoins"#, options: .regularExpression) != nil)
        // Upstream's ZoomMate RateWindow collapses unlimited/missing ceilings to zero.
        // Without a reset or a nonzero fraction, retain an unknown quota rather than 100%.
        let zoomUnknownLimit = descriptor.id == .zoommate
            && usage.primary?.usedPercent == 0 && usage.primary?.resetsAt == nil
        let textOnly = bobUnknownLimit || zoomUnknownLimit || descriptor.metadata.balanceOnly || descriptor.id == .azureopenai || descriptor.id == .groq
            || (descriptor.id == .crof && usage.secondary == nil)
            || (descriptor.id == .venice && usage.primary?.resetDescription?.contains("epoch allocation") != true)
        if textOnly {
            for (index, window) in [usage.primary, usage.secondary, usage.tertiary].enumerated() {
                if let text = window?.resetDescription, !text.isEmpty {
                    windows.append(LimitWindow(id: "reported-\(index)",
                        label: [labels.primary, labels.secondary, labels.tertiary][index],
                        displayValue: zoomUnknownLimit && text == "Credits" ? "Quota not reported" : text))
                }
            }
        } else if descriptor.id == .llmproxy {
            append(usage.primary, id: "primary", label: labels.primary)
            for (id, label, window) in [("secondary", "Requests", usage.secondary), ("tertiary", "Tokens", usage.tertiary)] {
                if let detail = window?.resetDescription, !detail.isEmpty {
                    windows.append(LimitWindow(id: id, label: label, displayValue: detail))
                }
            }
        } else {
            append(usage.primary, id: "primary", label: labels.primary)
            if descriptor.id == .crof, let text = usage.secondary?.resetDescription {
                windows.append(LimitWindow(id: "secondary", label: labels.secondary, displayValue: text))
            } else {
                append(usage.secondary, id: "secondary", label: labels.secondary)
            }
            append(usage.tertiary, id: "tertiary", label: labels.tertiary)
        }
        let extraWindows = descriptor.id == .llmproxy ? (usage.extraRateWindows ?? [])
            : descriptor.presentation.extraRateWindows(snapshot: usage)
        for (index, extra) in extraWindows.enumerated() {
            append(extra.window, id: "extra-\(index)-\(extra.id)", label: extra.title,
                   known: descriptor.id != .llmproxy && extra.usageKnown)
        }
        if let cost = usage.providerCost, cost.used.isFinite, cost.limit.isFinite {
            let fraction = cost.limit > 0 ? Self.displayableFraction(cost.used / cost.limit) : nil
            let amount = cost.used.formatted(.number.precision(.fractionLength(0...4))) + " " + cost.currencyCode
            let ceiling = cost.limit.formatted(.number.precision(.fractionLength(0...4))) + " " + cost.currencyCode
            windows.append(LimitWindow(id: "spend", label: cost.period ?? "Reported usage",
                usedFraction: fraction, resetsAt: cost.resetsAt, displayValue: fraction == nil ? amount : "\(amount) / \(ceiling)"))
            if let balance = cost.balance, balance.isFinite {
                windows.append(LimitWindow(id: "balance", label: "Balance",
                    displayValue: balance.formatted(.number.precision(.fractionLength(0...4))) + " " + cost.currencyCode))
            }
        }
        if let credits = result.credits, credits.balanceReadSucceeded, credits.remaining.isFinite {
            windows.append(LimitWindow(id: "credits", label: "Credits remaining",
                displayValue: credits.remaining.formatted(.number.precision(.fractionLength(0...4)))))
        }
        for (sectionIndex, section) in usage.details.enumerated() {
            for (rowIndex, row) in section.rows.enumerated() {
                let ratio = row.progress.flatMap { Self.displayableFraction($0.used / $0.total) }
                windows.append(LimitWindow(id: "detail-\(sectionIndex)-\(rowIndex)", group: section.title,
                    label: row.label, usedFraction: ratio,
                    displayValue: [row.value, row.secondaryValue].compactMap { $0 }.joined(separator: " · ")))
            }
        }
        // Ask the provider's projection for its own period and token semantics.
        // OpenAI Admin and Mistral keep their history in dedicated snapshots.
        let tokenHistory = usage.costUsage ?? descriptor.presentation.menuCard.primaryCostHistory(
            snapshot: usage, tokenSnapshot: nil)
        if let history = tokenHistory {
            if let total = history.last30DaysTokens, total >= 0 {
                let period = history.historyCoverageIsEstablished
                    ? (history.historyLabel ?? "Reported \(history.historyDays)-day period")
                    : "Period unavailable"
                windows.append(LimitWindow(id: "reported-tokens", label: "Tokens · \(period)", used: total))
            } else if let total = history.sessionTokens, total >= 0 {
                let period = descriptor.tokenCost.primaryValue == .latestDaily ? "Latest day" : "Session"
                windows.append(LimitWindow(id: "reported-tokens", label: "Tokens · \(period)", used: total))
            }
        }
        if descriptor.id == .bedrock, let detail = usage.loginMethod(for: descriptor.id)?
            .components(separatedBy: " - ").first(where: { $0.contains("tokens") }) {
            windows.append(LimitWindow(id: "reported-token-detail", label: "Reported tokens", displayValue: detail))
        }
        let id = ExtendedProviderCatalog.localID(descriptor.id)
        let headline = windows.first(where: { $0.usedFraction != nil })?.id ?? windows.first?.id
        return ProviderSnapshot(id: id, displayName: descriptor.metadata.displayName,
            glyph: NotchProviderCatalog.glyph(for: id),
            fidelity: usage.dataConfidence == .estimated ? .derived : .official,
            status: .ok,
            windows: windows, headlineID: headline, accountPlan: usage.loginMethod(for: descriptor.id))
    }
}

struct ExtendedProviderFetchFailure: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}
