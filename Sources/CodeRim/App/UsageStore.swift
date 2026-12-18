import CodeRimUsageCore
import AppKit
import Foundation
import SwiftUI

@MainActor
final class UsageStore: ObservableObject {
    let provider: UsageProvider
    @Published private(set) var snapshot = UsageSnapshot.empty
    // The day and zone belong to the aggregate, even if a scan finishes after midnight.
    private(set) var localPeriods: (asOf: Date, timeZoneIdentifier: String)?
    @Published private(set) var hasLoadedSnapshot = false
    @Published private(set) var isRefreshing = false
    @Published private(set) var isImportingHistory = false
    @Published private(set) var isMaintainingData = false
    @Published private(set) var statusMessage = "Looking for Codex usage…"
    @Published private(set) var lastSourceRefreshAt: Date?
    @Published private(set) var dataOperationMessage: String?
    @Published private(set) var dataOperationFailed = false
    @Published private(set) var dataStatistics = DataStatistics.empty
    @Published private(set) var sourceCount = 0
    @Published private(set) var analyticsSnapshots: [AnalyticsRange: AnalyticsSnapshot] = [:]
    @Published private(set) var isAnalyticsRefreshing = false
    @Published private(set) var analyticsStatusMessage = "Analytics are ready to load"

    private let defaults: UserDefaults
    private var collector: CodexUsageCollector?
    private var collectorSetup: Task<CodexUsageCollector, Error>?
    private let makeCollector: @Sendable (UsageProvider) throws -> CodexUsageCollector
    private var sourceRoots: [URL] { collector?.roots ?? [] }
    private var watcher: CodexSessionWatcher?
    private var watcherTask: Task<Void, Never>?
    private var debounceTask: Task<Void, Never>?
    private var refreshSchedulerTask: Task<Void, Never>?
    private var wakeTask: Task<Void, Never>?
    private var defaultsTask: Task<Void, Never>?
    private var clockChangeTask: Task<Void, Never>?
    private var timeZoneChangeTask: Task<Void, Never>?
    private var calendarBoundaryTask: Task<Void, Never>?
    private var refreshRequests = UsageRefreshRequests()
    private var needsPeriodRecalculation = false
    private var requestedAnalyticsRanges: Set<AnalyticsRange> = [.today]
    private var analyticsRevision: UInt64 = 0
    private var analyticsRequests: [AnalyticsRange: UUID] = [:]
    private var lastAutomaticAnalyticsRevision: UInt64?
    private var analyticsRefreshDates: [AnalyticsRange: Date] = [:]
    private(set) var analyticsCalendars: [AnalyticsRange: Calendar] = [:]
    private var previousWeekStartRawValue = WeekStart.monday.rawValue
    private var previousRefreshPolicy = UsageRefreshPolicy(nil)

    var sourceStatusText: String {
        if !hasLoadedSnapshot || (isRefreshing && lastSourceRefreshAt == nil) {
            return "Checking…"
        }
        if sourceCount > 0 {
            return "Connected"
        }
        return "No session files found"
    }

    var operationAwareStatusSymbol: String {
        if isRefreshing || isMaintainingData || isImportingHistory {
            return "arrow.triangle.2.circlepath"
        }
        return switch snapshot.quality {
        case .exact, .partial: "checkmark.circle"
        case .stale: "exclamationmark.triangle"
        case .unavailable: "questionmark.circle"
        case .error: "exclamationmark.triangle"
        }
    }

    init(
        provider: UsageProvider = .codex,
        analyticsSnapshots: [AnalyticsRange: AnalyticsSnapshot] = [:],
        initialSnapshot: UsageSnapshot? = nil,
        automaticallyRefresh: Bool = true,
        collector: CodexUsageCollector? = nil,
        defaults: UserDefaults = .standard,
        makeCollector: @escaping @Sendable (UsageProvider) throws -> CodexUsageCollector = { provider in
            let database = try SQLiteDatabase(url: provider.databaseURL)
            return CodexUsageCollector(database: database, roots: provider.sourceRoots(), provider: provider)
        }
    ) {
        self.provider = provider
        self.collector = collector
        self.makeCollector = makeCollector
        self.defaults = defaults
        statusMessage = "Looking for \(provider.title) usage…"
        self.analyticsSnapshots = analyticsSnapshots
        requestedAnalyticsRanges.formUnion(analyticsSnapshots.keys)
        if let initialSnapshot {
            self.snapshot = initialSnapshot
            hasLoadedSnapshot = true
            lastSourceRefreshAt = initialSnapshot.updatedAt
            statusMessage = initialSnapshot.updatedAt == nil ? "No \(provider.title) usage found" : "Updated"
        }
        guard automaticallyRefresh else { return }
        startAutomaticRefresh()
    }

    func startAutomaticRefresh() {
        guard refreshSchedulerTask == nil else { return }
        previousWeekStartRawValue = storedWeekStartRawValue
        previousRefreshPolicy = currentRefreshPolicy
        refreshSchedulerTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(5))
                guard !Task.isCancelled, let self else { return }
                self.refreshIfScheduled()
            }
        }
        if !sourceRoots.isEmpty { updateWatcher(for: previousRefreshPolicy) }
        wakeTask = Task { [weak self] in
            let notifications = NSWorkspace.shared.notificationCenter.notifications(
                named: NSWorkspace.didWakeNotification
            )
            for await _ in notifications {
                guard !Task.isCancelled else { return }
                if self?.currentRefreshPolicy.pollingInterval == nil {
                    await self?.recalculateVisiblePeriods()
                } else {
                    await self?.refresh()
                }
            }
        }
        defaultsTask = Task { [weak self] in
            let notifications = NotificationCenter.default.notifications(
                named: UserDefaults.didChangeNotification,
                object: nil
            )
            for await _ in notifications {
                guard !Task.isCancelled, let self else { return }
                let weekStart = self.storedWeekStartRawValue
                if weekStart != self.previousWeekStartRawValue {
                    self.previousWeekStartRawValue = weekStart
                    await self.recalculateVisiblePeriods()
                    guard !Task.isCancelled else { return }
                }
                let policy = self.currentRefreshPolicy
                if policy != self.previousRefreshPolicy {
                    self.previousRefreshPolicy = policy
                    self.updateWatcher(for: policy)
                    await self.refresh()
                }
            }
        }
        clockChangeTask = Task { [weak self] in
            let notifications = NotificationCenter.default.notifications(named: .NSSystemClockDidChange)
            for await _ in notifications {
                guard !Task.isCancelled else { return }
                self?.scheduleCalendarBoundary()
                await self?.recalculateVisiblePeriods()
            }
        }
        timeZoneChangeTask = Task { [weak self] in
            let notifications = NotificationCenter.default.notifications(named: .NSSystemTimeZoneDidChange)
            for await _ in notifications {
                guard !Task.isCancelled else { return }
                self?.scheduleCalendarBoundary()
                await self?.recalculateVisiblePeriods()
            }
        }
        scheduleCalendarBoundary()
    }

    func stopAutomaticRefresh() {
        stopWatcher()
        debounceTask?.cancel()
        debounceTask = nil
        refreshSchedulerTask?.cancel()
        refreshSchedulerTask = nil
        wakeTask?.cancel()
        wakeTask = nil
        defaultsTask?.cancel()
        defaultsTask = nil
        clockChangeTask?.cancel()
        clockChangeTask = nil
        timeZoneChangeTask?.cancel()
        timeZoneChangeTask = nil
        calendarBoundaryTask?.cancel()
        calendarBoundaryTask = nil
    }

    func refresh(forceAnalytics: Bool = true) async {
        guard let forceAnalytics = refreshRequests.begin(
            whileBusy: isMaintainingData || isRefreshing, forceAnalytics: forceAnalytics
        ) else { return }
        isRefreshing = true
        await DiagnosticsLogger.shared.record(.refreshStarted)
        defer {
            isRefreshing = false
            if refreshRequests.takePending() {
                scheduleContinuationRefresh()
            }
        }

        do {
            let collector = try await collector()
            let weekStart = selectedWeekStart
            if snapshot.updatedAt == nil {
                let now = Date()
                let calendar = Calendar.current
                let cached = try await collector.cachedSnapshot(now: now, calendar: calendar, weekStart: weekStart)
                hasLoadedSnapshot = true
                if cached.updatedAt != nil {
                    localPeriods = (now, calendar.timeZone.identifier)
                    snapshot = cached
                    statusMessage = "Updating local usage…"
                } else {
                    statusMessage = "Scanning local \(provider.title) usage…"
                }
            }
            let now = Date()
            let calendar = Calendar.current
            let result = try await collector.refresh(now: now, calendar: calendar, weekStart: weekStart)
            localPeriods = (now, calendar.timeZone.identifier)
            if !hasLoadedSnapshot { hasLoadedSnapshot = true }
            let snapshotChanged = result.snapshot != snapshot
            if snapshotChanged {
                snapshot = result.snapshot
            }
            if dataStatistics != result.statistics { dataStatistics = result.statistics }
            if sourceCount != result.sourceCount { sourceCount = result.sourceCount }
            lastSourceRefreshAt = Date()
            if isImportingHistory != result.hasMoreWork { isImportingHistory = result.hasMoreWork }
            if forceAnalytics || snapshotChanged || automaticAnalyticsRefreshIsDue(revision: result.analyticsRevision) {
                invalidateAnalytics(clearSnapshots: false)
                if await refreshRequestedAnalytics(using: collector) {
                    lastAutomaticAnalyticsRevision = result.analyticsRevision
                }
            }
            resumeWatcherIfNeeded()
            await DiagnosticsLogger.shared.record(
                .refreshCompleted(
                    quality: result.snapshot.quality,
                    sourceCount: result.sourceCount,
                    processedBytes: result.processedBytes
                )
            )
            if result.hasMoreWork {
                statusMessage = "Importing local history…"
                scheduleContinuationRefresh()
            } else {
                switch result.snapshot.quality {
                case .exact, .partial:
                    statusMessage = result.snapshot.updatedAt == nil ? "No \(provider.title) usage found" : "Updated just now"
                case .stale:
                    statusMessage = "Refresh failed"
                case .unavailable:
                    statusMessage = result.sourceCount == 0 ? "\(provider.title) sessions not found" : "No \(provider.title) usage found"
                case .error:
                    statusMessage = "Refresh failed"
                }
            }
            await applyPendingPeriodChanges()
        } catch is CancellationError {
            isImportingHistory = false
            hasLoadedSnapshot = true
            statusMessage = "Refresh cancelled"
        } catch {
            isImportingHistory = false
            hasLoadedSnapshot = true
            await DiagnosticsLogger.shared.record(
                .refreshFailed(hasCachedSnapshot: snapshot.updatedAt != nil)
            )
            let resourceMessage: String? = switch error {
            case CodexSourceDiscoveryError.sourceLimitExceeded:
                "Too many \(provider.title) session files to scan safely"
            case SQLiteDatabaseError.resourceLimit:
                "Local database safety limit reached"
            case SQLiteDatabaseError.unsupportedSchema:
                "Update CodeRim to read local usage saved by a newer version"
            default:
                nil
            }
            if let resourceMessage {
                snapshot.quality = snapshot.updatedAt == nil ? .error : .stale
                statusMessage = resourceMessage
            } else if snapshot.updatedAt != nil {
                snapshot.quality = .stale
                statusMessage = "Refresh failed"
            } else {
                snapshot.quality = .error
                statusMessage = "Unable to read local usage"
            }
        }
    }

    func rebuildStatistics() async { await maintainData(rebuilding: true) }

    func clearLocalHistory() async { await maintainData(rebuilding: false) }

    private func maintainData(rebuilding: Bool) async {
        guard !isMaintainingData, !isRefreshing else { return }
        isMaintainingData = true
        statusMessage = rebuilding ? "Rebuilding local statistics…" : "Clearing local history…"
        dataOperationMessage = statusMessage
        dataOperationFailed = false
        invalidateAnalytics(clearSnapshots: true)
        defer { isMaintainingData = false }

        do {
            let collector = try await collector()
            let weekStart = selectedWeekStart
            let now = Date()
            let calendar = Calendar.current
            let result = if rebuilding {
                try await collector.rebuild(now: now, calendar: calendar, weekStart: weekStart)
            } else {
                try await collector.clearLocalHistory(at: now, calendar: calendar, weekStart: weekStart)
            }
            localPeriods = (now, calendar.timeZone.identifier)
            snapshot = result.snapshot
            hasLoadedSnapshot = true
            dataStatistics = result.statistics
            sourceCount = result.sourceCount
            lastSourceRefreshAt = Date()
            isImportingHistory = result.hasMoreWork
            await refreshRequestedAnalytics(using: collector)
            await DiagnosticsLogger.shared.record(rebuilding
                ? .rebuildCompleted(quality: result.snapshot.quality) : .clearCompleted)
            let completion = rebuilding ? "Rebuild complete" : (result.maintenanceWarning ?? "Local history cleared")
            statusMessage = result.hasMoreWork ? "Importing local history…" : completion
            dataOperationMessage = statusMessage
            dataOperationFailed = !rebuilding && result.maintenanceWarning != nil
            await applyPendingPeriodChanges()
            // A watched source can change while a different source is being rebuilt.
            // Drain requests after the final suspension and coalesce them with any continuation.
            if refreshRequests.takePending() || result.hasMoreWork { scheduleContinuationRefresh() }
        } catch {
            await DiagnosticsLogger.shared.record(rebuilding ? .rebuildFailed : .clearFailed)
            snapshot.quality = snapshot.updatedAt == nil ? .error : .stale
            statusMessage = rebuilding ? "Unable to rebuild statistics" : "Unable to clear local history"
            dataOperationMessage = statusMessage
            dataOperationFailed = true
        }
    }

    private func collector() async throws -> CodexUsageCollector {
        if let collector { return collector }

        // Initial history and the first refresh can both arrive before the database opens.
        let setup = collectorSetup ?? Task.detached(priority: .utility) { [provider, makeCollector] in
            try makeCollector(provider)
        }
        collectorSetup = setup
        defer {
            // A late waiter on a failed setup must not clear a newer retry.
            if collectorSetup == setup { collectorSetup = nil }
        }
        let ready = try await setup.value
        if collector == nil {
            collector = ready
            resumeWatcherIfNeeded()
        }
        return ready
    }

    func analyticsSnapshot(for range: AnalyticsRange) -> AnalyticsSnapshot? {
        analyticsSnapshots[range]
    }

    func refreshAnalytics(range: AnalyticsRange) async {
        requestedAnalyticsRanges.insert(range)
        guard !isMaintainingData else { return }
        let revision = analyticsRevision
        do {
            let collector = try await collector()
            guard revision == analyticsRevision, !isMaintainingData, !Task.isCancelled else { return }
            await refreshAnalytics(range: range, using: collector)
        } catch {
            guard revision == analyticsRevision, !Task.isCancelled else { return }
            analyticsStatusMessage = analyticsSnapshots[range] == nil
                ? "Analytics are unavailable"
                : "Showing the last analytics snapshot"
        }
    }

    @discardableResult
    private func refreshAnalytics(range: AnalyticsRange, using collector: CodexUsageCollector) async -> Bool {
        let request = UUID()
        let revision = analyticsRevision
        analyticsRequests[range] = request
        isAnalyticsRefreshing = true
        defer {
            if analyticsRequests[range] == request { analyticsRequests.removeValue(forKey: range) }
            isAnalyticsRefreshing = !analyticsRequests.isEmpty
        }
        do {
            let calendar = Calendar.current
            let snapshot = try await collector.analyticsSnapshot(range: range, calendar: calendar)
            guard revision == analyticsRevision, analyticsRequests[range] == request,
                  !Task.isCancelled else { return false }
            analyticsSnapshots[range] = snapshot
            analyticsRefreshDates[range] = snapshot.through
            analyticsCalendars[range] = calendar
            analyticsStatusMessage = "Analytics updated"
            return true
        } catch {
            guard revision == analyticsRevision, analyticsRequests[range] == request,
                  !Task.isCancelled else { return false }
            analyticsStatusMessage = analyticsSnapshots[range] == nil
                ? "Analytics are unavailable"
                : "Showing the last analytics snapshot"
            return false
        }
    }

    private func invalidateAnalytics(clearSnapshots: Bool) {
        // Results already in flight must not restore data from before maintenance
        // or supersede a newer import, even if their task finishes later.
        analyticsRevision &+= 1
        analyticsRequests.removeAll()
        isAnalyticsRefreshing = false
        if clearSnapshots {
            analyticsSnapshots.removeAll()
            analyticsRefreshDates.removeAll()
            analyticsCalendars.removeAll()
            lastAutomaticAnalyticsRevision = nil
        }
    }

    @discardableResult
    private func refreshRequestedAnalytics(using collector: CodexUsageCollector) async -> Bool {
        let revision = analyticsRevision
        var succeeded = true
        for range in AnalyticsRange.allCases where requestedAnalyticsRanges.contains(range) {
            guard revision == analyticsRevision, !Task.isCancelled else { return false }
            if !(await refreshAnalytics(range: range, using: collector)) { succeeded = false }
        }
        return succeeded
    }

    private func automaticAnalyticsRefreshIsDue(revision: UInt64, now: Date = Date(), calendar: Calendar = .current) -> Bool {
        guard lastAutomaticAnalyticsRevision == revision else { return true }
        return requestedAnalyticsRanges.contains { range in
            guard analyticsSnapshots[range] != nil, let refreshedAt = analyticsRefreshDates[range],
                  analyticsCalendars[range] == calendar else { return true }
            // Retitles and external DB writes are not session events. Bound
            // their cache lifetime, and rebuild buckets at hour/day rollover.
            let elapsed = now.timeIntervalSince(refreshedAt)
            let component: Calendar.Component = range == .today ? .hour : .day
            return elapsed < 0 || elapsed >= 60
                || calendar.dateInterval(of: component, for: refreshedAt)?.start
                    != calendar.dateInterval(of: component, for: now)?.start
        }
    }

    private func startWatcher(roots: [URL]) {
        guard watcher == nil else { return }
        let existingRoots = Array(
            Set(
                roots
                    .map { $0.deletingLastPathComponent().standardizedFileURL }
                    .filter { FileManager.default.fileExists(atPath: $0.path) }
            )
        ).sorted { $0.path < $1.path }
        guard !existingRoots.isEmpty else { return }

        let watcher = CodexSessionWatcher(roots: existingRoots, sourceRoots: roots)
        self.watcher = watcher
        watcher.start()
        watcherTask = Task { [weak self, watcher] in
            for await _ in watcher.events {
                guard !Task.isCancelled else { return }
                self?.scheduleRefresh()
            }
        }
    }

    private func stopWatcher() {
        watcherTask?.cancel()
        watcherTask = nil
        watcher?.stop()
        watcher = nil
    }

    /// A collector can finish setting up or reading after automatic refresh was stopped.
    /// Manual reads still complete, but only a running scheduler owns file observation.
    private func resumeWatcherIfNeeded() {
        guard refreshSchedulerTask != nil else { return }
        updateWatcher(for: currentRefreshPolicy)
    }

    private func updateWatcher(for policy: UsageRefreshPolicy) {
        if policy.usesFileEvents {
            startWatcher(roots: sourceRoots)
        } else {
            stopWatcher()
        }
    }

    private func scheduleRefresh() {
        guard debounceTask == nil, currentRefreshPolicy.usesFileEvents else { return }
        scheduleRefreshRegardlessOfMode(delay: .milliseconds(500))
    }

    private func scheduleContinuationRefresh() {
        scheduleRefreshRegardlessOfMode(delay: .milliseconds(100))
    }

    private func scheduleRefreshRegardlessOfMode(delay: Duration) {
        guard debounceTask == nil else { return }
        debounceTask = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            self?.debounceTask = nil
            await self?.refresh(forceAnalytics: false)
        }
    }

    private var currentRefreshPolicy: UsageRefreshPolicy {
        UsageRefreshPolicy(defaults.string(forKey: "refreshMode"))
    }

    private var selectedWeekStart: WeekStart {
        WeekStart(rawValue: storedWeekStartRawValue) ?? .monday
    }

    private var storedWeekStartRawValue: Int {
        defaults.object(forKey: "weekStart") == nil
            ? WeekStart.monday.rawValue
            : defaults.integer(forKey: "weekStart")
    }

    private func refreshIfScheduled(now: Date = Date()) {
        let elapsed = lastSourceRefreshAt.map { now.timeIntervalSince($0) }
        guard currentRefreshPolicy.shouldPoll(elapsed: elapsed) else { return }
        Task { await refresh(forceAnalytics: false) }
    }

    func recalculateVisiblePeriods(now: Date = Date(), calendar: Calendar = .current) async {
        guard !isMaintainingData, !isRefreshing else {
            needsPeriodRecalculation = true
            return
        }
        await loadVisiblePeriods(now: now, calendar: calendar)
    }

    // A clock or week change must not turn into a source import in manual mode.
    // Keep the active operation in charge until the cached periods are current.
    private func applyPendingPeriodChanges() async {
        while needsPeriodRecalculation && !Task.isCancelled {
            await loadVisiblePeriods(now: Date(), calendar: .current)
        }
    }

    private func loadVisiblePeriods(now: Date, calendar: Calendar) async {
        needsPeriodRecalculation = false
        do {
            let collector = try await collector()
            let cached = try await collector.cachedSnapshot(now: now, calendar: calendar, weekStart: selectedWeekStart)
            localPeriods = (now, calendar.timeZone.identifier)
            hasLoadedSnapshot = true
            if cached != snapshot {
                snapshot = cached
            }
            invalidateAnalytics(clearSnapshots: false)
            await refreshRequestedAnalytics(using: collector)
            if cached.quality != .exact {
                statusMessage = switch cached.quality {
                case .partial: cached.updatedAt == nil ? "No \(provider.title) usage found" : "Updated"
                case .stale: "Refresh failed"
                case .unavailable: "No \(provider.title) usage found"
                case .error: "Unable to read local usage"
                case .exact: statusMessage
                }
            }
        } catch {
            hasLoadedSnapshot = true
            if snapshot.updatedAt != nil {
                snapshot.quality = .stale
                statusMessage = "Refresh failed"
            } else {
                snapshot.quality = .error
                statusMessage = "Unable to read local usage"
            }
        }
    }

    private func scheduleCalendarBoundary() {
        calendarBoundaryTask?.cancel()
        calendarBoundaryTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let delay = self?.secondsUntilNextCalendarDay() else { return }
                try? await Task.sleep(for: .seconds(delay))
                guard !Task.isCancelled else { return }
                await self?.recalculateVisiblePeriods()
            }
        }
    }

    private func secondsUntilNextCalendarDay(now: Date = Date(), calendar: Calendar = .current) -> Double {
        let start = calendar.startOfDay(for: now)
        let next = calendar.date(byAdding: .day, value: 1, to: start)
            ?? now.addingTimeInterval(3_600)
        return max(1, next.timeIntervalSince(now) + 0.25)
    }

    deinit {
        watcherTask?.cancel()
        debounceTask?.cancel()
        refreshSchedulerTask?.cancel()
        wakeTask?.cancel()
        defaultsTask?.cancel()
        clockChangeTask?.cancel()
        timeZoneChangeTask?.cancel()
        calendarBoundaryTask?.cancel()
        watcher?.stop()
    }
}

enum RefreshMode: String, CaseIterable, Identifiable, Sendable {
    case automatic
    case thirtySeconds = "30"
    case oneMinute = "60"
    case twoMinutes = "120"
    case fiveMinutes = "300"
    case fifteenMinutes = "900"
    case thirtyMinutes = "1800"
    case manual

    var id: String { rawValue }

    var title: String {
        switch self {
        case .automatic: "Automatic"
        case .thirtySeconds: "30 Seconds"
        case .oneMinute: "1 Minute"
        case .twoMinutes: "2 Minutes"
        case .fiveMinutes: "5 Minutes"
        case .fifteenMinutes: "15 Minutes"
        case .thirtyMinutes: "30 Minutes"
        case .manual: "Manual"
        }
    }

    var usesFileEvents: Bool { UsageRefreshPolicy(rawValue).usesFileEvents }
    var pollingInterval: TimeInterval? { UsageRefreshPolicy(rawValue).pollingInterval }
}
