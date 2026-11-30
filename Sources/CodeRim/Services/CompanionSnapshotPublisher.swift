import CodeRimUsageCore
import Combine
import CodeRimShared
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif
import WidgetKit
import os

/// One sanitized snapshot for all installed providers, independent of notch visibility.
@MainActor
final class CompanionSnapshotPublisher {
    private static let log = Logger(subsystem: "dev.coderim.CodeRim", category: "companion")
    private var subscriptions: Set<AnyCancellable> = []
    private var lastWidgetReload: Date?
    private var lastWidgetPublished: CompanionSnapshot?
    private lazy var cliWriter = CompanionSnapshotWriter(label: "dev.coderim.companion.cli", write: { snapshot in
        try CompanionSnapshotFile.write(snapshot, to: CompanionSnapshotFile.cliURL)
    }, completion: { [weak self] snapshot, success in
        Task { @MainActor in
            if !success { Self.log.error("Could not publish CLI usage snapshot.") }
            if CompanionSnapshotFile.usesLocalFile { self?.didPublishWidget(snapshot, success: success) }
        }
    })
    private lazy var widgetWriter = CompanionSnapshotWriter(label: "dev.coderim.companion.widget", write: { snapshot in
        // Resolving an App Group URL may itself require filesystem/permission work.
        guard let url = CompanionSnapshotFile.widgetURL else { throw CompanionSnapshotFile.SnapshotError.invalidFile }
        try CompanionSnapshotFile.write(snapshot, to: url)
    }, completion: { [weak self] snapshot, success in
        Task { @MainActor in self?.didPublishWidget(snapshot, success: success) }
    })
    #if CODERIM_RUST_ACCOUNTING
    private struct HistoryInput {
        let models: [ModelUsageSummary]
        let buckets: [UsageBucket]
        let usage: TokenUsage
        let through: Date
        let quality: DataQuality
        let value: CompanionHistory

        func matches(_ snapshot: AnalyticsSnapshot) -> Bool {
            guard through == snapshot.through, quality == snapshot.quality, usage == snapshot.usage,
                  value.timeZoneIdentifier == TimeZone.current.identifier else { return false }
            // The saved arrays stay alive during comparison. Sharing the same immutable
            // buffer proves that its elements and all nested model arrays still match.
            func sharesElements<T>(_ previous: [T], _ current: [T]) -> Bool {
                guard previous.count == current.count else { return false }
                return previous.isEmpty || previous.withUnsafeBufferPointer { old in
                    current.withUnsafeBufferPointer { old.baseAddress == $0.baseAddress }
                }
            }
            return sharesElements(models, snapshot.models) && sharesElements(buckets, snapshot.buckets)
        }
    }
    private var histories: [CompanionProviderID: HistoryInput] = [:]

    private func history(_ id: CompanionProviderID, _ snapshot: AnalyticsSnapshot?) -> CompanionHistory? {
        guard let snapshot, snapshot.quality != .unavailable, snapshot.quality != .error else {
            histories.removeValue(forKey: id)
            return nil
        }
        if let held = histories[id], held.matches(snapshot) { return held.value }
        guard let value = Self.history(snapshot) else { return nil }
        histories[id] = HistoryInput(models: snapshot.models, buckets: snapshot.buckets, usage: snapshot.usage,
                                     through: snapshot.through, quality: snapshot.quality, value: value)
        return value
    }
    #else
    private func history(_ id: CompanionProviderID, _ snapshot: AnalyticsSnapshot?) -> CompanionHistory? {
        Self.history(snapshot)
    }
    #endif

    private var requestedHistory: Set<UsageProvider> = []
    private var localPeriodsAsOf: [UsageProvider: Date] = [:]
    private let codex: UsageStore
    private let claude: UsageStore
    private let limits: AccountLimitStore
    private let claudeIntegration: ClaudeIntegrationStore
    private let notch: NotchController

    init(codex: UsageStore, claude: UsageStore, limits: AccountLimitStore,
         claudeIntegration: ClaudeIntegrationStore, notch: NotchController = .shared) {
        self.codex = codex
        self.claude = claude
        self.limits = limits
        self.claudeIntegration = claudeIntegration
        self.notch = notch
        // UsageSnapshot.updatedAt is the last event date, not the aggregation date.
        // Every newly emitted aggregate was calculated for the current calendar.
        for store in [codex, claude] {
            store.$lastSourceRefreshAt.dropFirst().compactMap { $0 }.sink { [weak self, weak store] date in
                guard let store else { return }
                self?.localPeriodsAsOf[store.provider] = date
            }.store(in: &subscriptions)
            store.$snapshot.dropFirst().sink { [weak self, weak store] _ in
                guard let store else { return }
                self?.localPeriodsAsOf[store.provider] = Date()
            }.store(in: &subscriptions)
        }
        Publishers.MergeMany([
            codex.objectWillChange.eraseToAnyPublisher(),
            claude.objectWillChange.eraseToAnyPublisher(),
            limits.objectWillChange.eraseToAnyPublisher(),
            claudeIntegration.objectWillChange.eraseToAnyPublisher(),
            notch.objectWillChange.eraseToAnyPublisher()
        ])
        .debounce(for: .milliseconds(150), scheduler: RunLoop.main)
        .sink { [weak self] _ in self?.publish() }
        .store(in: &subscriptions)
        publish()
    }

    func publish(now: Date = Date()) {
        requestHistoryIfNeeded()
        let codexState: CompanionState = switch limits.status {
        case .ready: .ready
        case .stale: .stale
        case .disabled: .disabled
        case .loading: .loading
        case .unavailable: .unavailable
        }
        let claudeState: CompanionState = switch claudeIntegration.status {
        case .ready: .ready
        case .stale: .stale
        case .disabled: .disabled
        case .checking: .loading
        case .needsAccount: .needsAuth
        default: .unavailable
        }
        let readings = Dictionary(notch.snapshots.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let selected = notch.selectedProviderIDs
        #if CODERIM_RUST_ACCOUNTING
        if !selected.contains(CompanionProviderID.codex.rawValue) { histories.removeValue(forKey: .codex) }
        if !claudeIntegration.isEnabled || !selected.contains(CompanionProviderID.claude.rawValue) {
            histories.removeValue(forKey: .claude)
        }
        #endif
        let providers = Self.projectedProviders(selected: selected) { id in
            switch id {
            case .codex:
                return CompanionProvider(id: id.rawValue, name: id.name,
                    localUsage: Self.localUsage(codex, calculatedAt: localPeriodsAsOf[.codex]),
                    limits: Self.limitUsage(limits.snapshot, state: codexState,
                        codexPlan: CodexAccountStore.shared.currentPlanType),
                    history: history(.codex, codex.analyticsSnapshot(for: .thirtyDays)),
                    plan: CodexAccountStore.shared.currentPlanType)
            case .claude:
                return CompanionProvider(id: id.rawValue, name: id.name,
                    localUsage: claudeIntegration.isEnabled
                        ? Self.localUsage(claude, calculatedAt: localPeriodsAsOf[.claude]) : nil,
                    limits: Self.limitUsage(claudeIntegration.snapshot, state: claudeState),
                    history: claudeIntegration.isEnabled ? history(.claude, claude.analyticsSnapshot(for: .thirtyDays)) : nil)
            default:
                return Self.provider(id, snapshot: readings[id.rawValue],
                                     updatedAt: notch.lastUpdatedAt(providerID: id.rawValue))
            }
        }
        let snapshot = CompanionSnapshot(generatedAt: now, providers: providers)
        MobileConnectionStore.shared.receive(snapshot)
        cliWriter.submit(snapshot)
        if !CompanionSnapshotFile.usesLocalFile { widgetWriter.submit(snapshot) }
    }

    private func didPublishWidget(_ snapshot: CompanionSnapshot, success: Bool) {
        guard success else { Self.log.error("Could not publish widget usage snapshot."); return }
        let now = Date()
        let statesChanged = lastWidgetPublished?.providers.map { $0.limits.state }
            != snapshot.providers.map { $0.limits.state }
        if statesChanged || lastWidgetReload == nil || now.timeIntervalSince(lastWidgetReload!) >= 60 {
            WidgetCenter.shared.reloadAllTimelines()
            lastWidgetReload = now
        }
        lastWidgetPublished = snapshot
    }


    private func requestHistoryIfNeeded() {
        for store in [codex, claude] {
            guard notch.selectedProviderIDs.contains(store.provider.rawValue),
                  store.provider != .claude || claudeIntegration.isEnabled,
                  requestedHistory.insert(store.provider).inserted else { continue }
            Task { [weak store] in await store?.refreshAnalytics(range: .thirtyDays) }
        }
    }

    static func history(_ snapshot: AnalyticsSnapshot?) -> CompanionHistory? {
        guard let snapshot, snapshot.quality != .unavailable, snapshot.quality != .error else { return nil }
        let state: CompanionState = snapshot.quality == .stale ? .stale : snapshot.quality == .partial ? .partial : .ready
        #if CODERIM_RUST_ACCOUNTING
        if snapshot.buckets.count > 7 || snapshot.models.count > 8
            || snapshot.buckets.contains(where: { $0.models.count > 8 }),
           let rows = RustCostEstimator.history(snapshot) {
            func amount(_ i: Int) -> Double? {
                rows[i].available == 0 ? nil : NSDecimalNumber(decimal: rows[i].amount).doubleValue
            }
            let days = snapshot.buckets.indices.map { i in
                CompanionHistoryDay(date: snapshot.buckets[i].start, tokens: rows[i + 1].tokens,
                                    estimatedCostUSD: amount(i + 1), costIsPartial: rows[i + 1].partial != 0)
            }
            return CompanionHistory(state: state, updatedAt: snapshot.through, days: days,
                                    totalTokens: snapshot.usage.totalTokens, estimatedCostUSD: amount(0),
                                    costIsPartial: rows[0].partial != 0)
        }
        #endif
        let costs = CostChartSummary(snapshot: snapshot)
        let days = costs.buckets.map { value in
            CompanionHistoryDay(date: value.bucket.start, tokens: value.bucket.usage.totalTokens,
                estimatedCostUSD: value.cost.amountUSD.map { NSDecimalNumber(decimal: $0).doubleValue },
                costIsPartial: value.cost.isPartial)
        }
        return CompanionHistory(state: state, updatedAt: snapshot.through, days: days,
            totalTokens: snapshot.usage.totalTokens,
            estimatedCostUSD: costs.total.amountUSD.map { NSDecimalNumber(decimal: $0).doubleValue },
            costIsPartial: costs.total.isPartial)
    }

    // Catalog fields are immutable. Each snapshot changes only its own selected entries.
    private static let disabledCatalog = CompanionProviderID.allCases.map { disabled($0) }

    static func projectedProviders(
        selected: Set<String>, reading: (CompanionProviderID) -> CompanionProvider
    ) -> [CompanionProvider] {
        var providers = disabledCatalog
        if !selected.isEmpty {
            for (index, id) in CompanionProviderID.allCases.enumerated() where selected.contains(id.rawValue) {
                providers[index] = encodable(reading(id))
            }
        }
        return providers
    }

    static func disabled(_ id: CompanionProviderID) -> CompanionProvider {
        CompanionProvider(id: id.rawValue, name: id.name, localUsage: nil,
            limits: CompanionLimits(state: .disabled, updatedAt: nil, windows: [],
                                    message: "Add this provider in CodeRim Settings."),
            enabled: false)
    }

    static func provider(_ id: CompanionProviderID, snapshot: ProviderSnapshot?, updatedAt: Date?) -> CompanionProvider {
        guard let snapshot else {
            return CompanionProvider(id: id.rawValue, name: id.name, localUsage: nil,
                limits: CompanionLimits(state: .unavailable, updatedAt: nil, windows: [],
                    message: id == .ollamaLocal ? "Start Ollama and load a model." : "Open CodeRim to check the connection."))
        }
        let state: CompanionState = switch snapshot.status {
        case .ok: .ready
        case .stale: .stale
        case .needsAuth: .needsAuth
        case .accessDenied: .accessDenied
        case .unsupported: .unsupported
        case .error: .unavailable
        }
        let message: String? = switch state {
        case .needsAuth: "Configure this provider in CodeRim Settings, then refresh."
        case .accessDenied: "Allow access in CodeRim Settings."
        case .unsupported: snapshot.statusMessage ?? "Check this provider in CodeRim Settings."
        case .unavailable: "Usage is temporarily unavailable."
        default: nil
        }
        let windows: [CompanionLimitWindow] = (state == .ready || state == .stale) ? snapshot.windows.map {
            CompanionLimitWindow(id: $0.id,
                name: [$0.group, $0.label].compactMap { $0 }.joined(separator: " · "),
                durationMinutes: Self.minutes($0.duration),
                usedPercent: Self.percent($0.usedFraction), resetsAt: $0.resetsAt,
                remainingCount: $0.remaining, usedCount: $0.used,
                unit: id == .ollamaLocal ? ($0.id == "loaded" ? "models" : "MB") : nil, displayValue: $0.displayValue)
        } : []
        return CompanionProvider(id: id.rawValue, name: id.name, localUsage: nil,
            limits: CompanionLimits(state: state, updatedAt: updatedAt, windows: windows,
                staleAfterSeconds: 900, message: message, headlineID: snapshot.headlineID),
            fidelity: snapshot.fidelity.rawValue, plan: snapshot.accountPlan)
    }

    /// A provider's reported fraction as a percentage, as reported: over 100 stays over 100 (overuse is real).
    /// One that is no number at all once scaled (Copilot can report 1e307 used of 1) is unknown, not a value
    /// JSON cannot hold.
    static func percent(_ fraction: Double?) -> Double? {
        guard let fraction else { return nil }
        let percent = fraction * 100
        return percent.isFinite ? percent : nil
    }

    /// Whole minutes of a window, or 0 (unknown) for a length no Int holds.
    static func minutes(_ duration: TimeInterval?) -> Int {
        guard let duration, duration.isFinite, duration > 0 else { return 0 }
        let minutes = duration / 60
        return minutes < Double(Int32.max) ? Int(minutes) : 0
    }

    #if CODERIM_RUST_ACCOUNTING
    /// The wire model's local totals are integers. Its fallible floating-point values
    /// occur in the window readings, history costs and staleness interval.
    private static func publicationValues(_ provider: CompanionProvider) -> UInt8 {
        var values: [CRCompanionPublicationValue] = []
        values.reserveCapacity(4 + provider.limits.windows.count + (provider.history?.days.count ?? 0))
        func append(_ number: Double?, _ date: Date?) {
            values.append(CRCompanionPublicationValue(number: number ?? 0,
                                                      reference_date: date?.timeIntervalSinceReferenceDate ?? 0))
        }
        append(provider.limits.staleAfterSeconds, provider.limits.updatedAt)
        for window in provider.limits.windows { append(window.usedPercent, window.resetsAt) }
        if let local = provider.localUsage {
            append(nil, local.updatedAt)
            append(nil, local.periodsAsOf)
        }
        if let history = provider.history {
            append(history.estimatedCostUSD, history.updatedAt)
            for day in history.days { append(day.estimatedCostUSD, day.date) }
        }
        return cr_companion_publication_values(values, values.count)
    }
    #endif

    /// A provider whose projection still cannot be written is replaced by an unavailable entry, so it alone
    /// is missing from the CLI and widgets, never everyone else's numbers.
    static func encodable(_ provider: CompanionProvider) -> CompanionProvider {
        #if CODERIM_RUST_ACCOUNTING
        let disposition = Int(publicationValues(provider))
        if disposition == CR_COMPANION_ENCODABLE { return provider }
        let needsEncoder = disposition == CR_COMPANION_CHECK_ENCODER
        #else
        let needsEncoder = true
        #endif
        if needsEncoder {
            let encoder = JSONEncoder()
            encoder.dateEncodingStrategy = .iso8601
            if (try? encoder.encode(provider)) != nil { return provider }
        }
        return CompanionProvider(id: provider.id, name: provider.name, localUsage: nil,
            limits: CompanionLimits(state: .unavailable, updatedAt: nil, windows: [],
                                    message: "Usage is temporarily unavailable."),
            enabled: provider.enabled)
    }

    static func localUsage(_ store: UsageStore, calculatedAt: Date?) -> CompanionLocalUsage? {
        guard store.hasLoadedSnapshot, let calculatedAt else { return nil }
        let snapshot = store.snapshot
        let state: CompanionState = switch snapshot.quality {
        case .exact: .ready
        case .partial: .partial
        case .stale: .stale
        case .unavailable, .error: .unavailable
        }
        var totals: [String: CompanionTokens] = [:]
        for (period, value) in [
            (CompanionPeriod.today, snapshot.today), (.week, snapshot.week),
            (.month, snapshot.month), (.allTime, snapshot.allTime)
        ] {
            totals[period.rawValue] = CompanionTokens(inputTokens: value.inputTokens,
                cachedInputTokens: value.cachedInputTokens, outputTokens: value.outputTokens)
        }
        return CompanionLocalUsage(state: state, updatedAt: store.lastSourceRefreshAt,
            periodsAsOf: calculatedAt, totals: totals, historyComplete: !snapshot.historyIncomplete)
    }

    static func limitUsage(_ snapshot: AccountLimitsSnapshot?, state: CompanionState,
                           codexPlan: String? = nil) -> CompanionLimits {
        let visible = state == .ready || state == .stale
        let source = CodexPlanLimits.visibleWindows(snapshot?.windows ?? [], plan: codexPlan)
        let namesAreNeeded = Set(source.map(\.displayName)).count > 1
        let windows = visible ? source.map {
            CompanionLimitWindow(id: $0.id, name: namesAreNeeded ? "\($0.displayName) · \($0.windowLabel)" : $0.windowLabel,
                durationMinutes: $0.windowDurationMinutes, usedPercent: $0.usedPercent,
                resetsAt: $0.resetsAt)
        } : []
        return CompanionLimits(state: state, updatedAt: visible ? snapshot?.fetchedAt : nil,
            windows: windows, headlineID: NotchLimitMapping.headlineID(source))
    }
}
