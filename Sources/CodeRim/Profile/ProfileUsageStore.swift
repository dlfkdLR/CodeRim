import CodeRimUsageCore
import AppKit
import Foundation
import SwiftUI

@MainActor
final class ProfileUsageStore: ObservableObject {
    nonisolated static let enabledPreferenceKey = "profileSyncEnabled"

    @Published private(set) var snapshot: ProfileUsageSnapshot?
    @Published private(set) var isEnabled: Bool
    @Published private(set) var isRefreshing = false
    @Published private(set) var status: ProfileUsageStatus

    var statusMessage: String { status.message }

    private let defaults: UserDefaults
    private let fetcher: ProfileUsageFetching
    private var pollingTask: Task<Void, Never>?
    private var identityTask: Task<Void, Never>?
    private var observedAccountKey: String?
    // The app will request the current profile as soon as this selection's
    // limits finish. An older generation never prevents a new request.
    var pendingAccountRefresh: UInt64?
    #if CODERIM_RUST_ACCOUNTING
    weak var observedAccounts: CodexAccountStore?
    #endif
    private var defaultsTask: Task<Void, Never>?
    private var automaticRefreshTask: Task<Void, Never>?
    private var calendarContextTasks: [Task<Void, Never>] = []
    private var calendarBoundaryTask: Task<Void, Never>?
    private var inFlightFetchTask: Task<ProfileUsageSnapshot, any Error>?
    private var inFlightRefreshID: UUID?
    private let allowsAccountTotals: Bool
    private var enabledGeneration = 0
    private var observedWeekStartRawValue: Int

    init(
        defaults: UserDefaults = .standard,
        allowsAccountTotals: Bool = true,
        fetcher: @escaping ProfileUsageFetching = { now, calendar, weekStart in
            try await ChatGPTProfileClient().fetch(
                now: now,
                calendar: calendar,
                weekStart: weekStart
            )
        }
    ) {
        self.defaults = defaults
        self.allowsAccountTotals = allowsAccountTotals
        self.fetcher = fetcher
        let enabled = ProfileSyncDecision(allowed: allowsAccountTotals,
            requested: defaults.object(forKey: Self.enabledPreferenceKey) as? Bool ?? false).enabled
        isEnabled = enabled
        status = enabled ? .idle : .disabled
        observedWeekStartRawValue = Self.storedWeekStartRawValue(in: defaults)
        guard allowsAccountTotals else { return }
        defaultsTask = Task { [weak self] in
            let notifications = NotificationCenter.default.notifications(
                named: UserDefaults.didChangeNotification,
                object: nil
            )
            for await _ in notifications {
                guard !Task.isCancelled else { return }
                self?.synchronizeEnabledPreference()
            }
        }
        for (center, name) in [(NotificationCenter.default, Notification.Name.NSSystemClockDidChange),
                               (NotificationCenter.default, Notification.Name.NSSystemTimeZoneDidChange),
                               (NSWorkspace.shared.notificationCenter, NSWorkspace.didWakeNotification)] {
            calendarContextTasks.append(Task { [weak self] in
                for await _ in center.notifications(named: name) {
                    guard !Task.isCancelled else { return }
                    self?.handleCalendarContextChange()
                }
            })
        }
        scheduleCalendarBoundary()
    }

    /// Started only by the production app; fixture stores remain offline.
    func startAutomaticRefresh() {
        guard allowsAccountTotals, pollingTask == nil else { return }
        pollingTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(300))
                guard !Task.isCancelled, let self else { return }
                await self.refresh(weekStart: self.selectedWeekStart)
            }
        }
        startIdentityObservationIfNeeded()
    }

    private func startIdentityObservationIfNeeded() {
        guard isEnabled, pollingTask != nil, identityTask == nil else { return }
        observedAccountKey = try? ProfileCredential.currentAccountKey(in: defaults)
        identityTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(2))
                guard !Task.isCancelled, let self else { return }
                self.synchronizeAccountSelection()
            }
        }
    }

    #if CODERIM_RUST_ACCOUNTING
    func acknowledgeAccountSelection() {
        // The app has already queued this selection's refresh. A later change
        // to the stored marker must still invalidate the displayed totals.
        guard identityTask != nil else { return }
        observedAccountKey = try? ProfileCredential.currentAccountKey(in: defaults)
    }
    #endif

    func synchronizeAccountSelection() {
        guard identityTask != nil else { return }
        let current = try? ProfileCredential.currentAccountKey(in: defaults)
        guard current != observedAccountKey else { return }
        observedAccountKey = current
        scheduleAutomaticRefresh(selectionChanged: true)
    }

    deinit {
        pollingTask?.cancel()
        identityTask?.cancel()
        defaultsTask?.cancel()
        automaticRefreshTask?.cancel()
        calendarContextTasks.forEach { $0.cancel() }
        calendarBoundaryTask?.cancel()
        inFlightFetchTask?.cancel()
    }

    func setEnabled(_ enabled: Bool) {
        defaults.set(enabled, forKey: Self.enabledPreferenceKey)
        applyEnabledState(ProfileSyncDecision(allowed: allowsAccountTotals, requested: enabled).enabled)
    }

    func enableAndRefresh() {
        setEnabled(true)
        if isEnabled { scheduleAutomaticRefresh() }
    }

    func synchronizeEnabledPreference() {
        let requested = allowsAccountTotals && (defaults.object(forKey: Self.enabledPreferenceKey) as? Bool ?? false)
        let wasEnabled = isEnabled
        let weekStartRawValue = Self.storedWeekStartRawValue(in: defaults)
        let decision = ProfileSyncDecision(allowed: allowsAccountTotals, requested: requested,
            wasEnabled: wasEnabled, weekStartChanged: weekStartRawValue != observedWeekStartRawValue)
        observedWeekStartRawValue = weekStartRawValue
        applyEnabledState(decision.enabled)
        if decision.invalidateSnapshot {
            invalidateSnapshotForCalendarContextChange()
        }
        if decision.scheduleRefresh {
            scheduleAutomaticRefresh()
        }
    }

    private func applyEnabledState(_ enabled: Bool) {
        guard enabled != isEnabled else { return }
        enabledGeneration &+= 1
        isEnabled = enabled
        if enabled {
            status = snapshot == nil ? .idle : .ready
            scheduleCalendarBoundary()
            startIdentityObservationIfNeeded()
        } else {
            identityTask?.cancel()
            identityTask = nil
            observedAccountKey = nil
            automaticRefreshTask?.cancel()
            automaticRefreshTask = nil
            calendarBoundaryTask?.cancel()
            calendarBoundaryTask = nil
            inFlightFetchTask?.cancel()
            snapshot = nil
            status = .disabled
        }
    }

    private func scheduleAutomaticRefresh(selectionChanged: Bool = false) {
        #if CODERIM_RUST_ACCOUNTING
        // Selection can also change while history is disabled. Reconcile cached
        // menu metadata before scheduling. A switch callback owns its own refresh.
        observedAccounts?.refreshCurrentPlanType()
        #endif
        guard pendingAccountRefresh != AccountSwitchActivity.generation else { return }
        if selectionChanged {
            clearForAccountSwitch()
        } else {
            automaticRefreshTask?.cancel()
        }
        let weekStart = selectedWeekStart
        let generation = enabledGeneration
        automaticRefreshTask = Task { [weak self] in
            guard let self else { return }
            while self.isRefreshing && !Task.isCancelled {
                for await _ in self.$isRefreshing.first(where: { !$0 }).values { break }
            }
            guard !Task.isCancelled, self.isEnabled, self.enabledGeneration == generation else { return }
            await self.refresh(weekStart: weekStart)
            if !Task.isCancelled {
                self.automaticRefreshTask = nil
            }
        }
    }

    private var selectedWeekStart: WeekStart {
        let rawValue = Self.storedWeekStartRawValue(in: defaults)
        return WeekStart(rawValue: rawValue) ?? .monday
    }

    func handleCalendarContextChange() {
        scheduleCalendarBoundary()
        guard isEnabled else { return }
        invalidateSnapshotForCalendarContextChange()
        scheduleAutomaticRefresh()
    }

    func clearForAccountSwitch() {
        invalidateSnapshotForCalendarContextChange()
    }

    private func invalidateSnapshotForCalendarContextChange() {
        enabledGeneration &+= 1
        automaticRefreshTask?.cancel()
        automaticRefreshTask = nil
        inFlightFetchTask?.cancel()
        snapshot = nil
        status = isEnabled ? .idle : .disabled
    }

    private func scheduleCalendarBoundary() {
        calendarBoundaryTask?.cancel()
        guard isEnabled else {
            calendarBoundaryTask = nil
            return
        }
        calendarBoundaryTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let delay = self?.secondsUntilNextCalendarDay() else { return }
                do {
                    try await Task.sleep(for: .seconds(delay))
                } catch {
                    return
                }
                guard !Task.isCancelled else { return }
                self?.handleCalendarContextChange()
            }
        }
    }

    private func secondsUntilNextCalendarDay(
        now: Date = Date(),
        calendar: Calendar = .current
    ) -> Double {
        let start = calendar.startOfDay(for: now)
        let next = calendar.date(byAdding: .day, value: 1, to: start)
            ?? now.addingTimeInterval(3_600)
        return max(1, next.timeIntervalSince(now) + 0.25)
    }

    private nonisolated static func storedWeekStartRawValue(in defaults: UserDefaults) -> Int {
        defaults.object(forKey: "weekStart") == nil
            ? WeekStart.monday.rawValue
            : defaults.integer(forKey: "weekStart")
    }

    func refresh(
        now: Date = Date(),
        calendar: Calendar = .current,
        weekStart: WeekStart = .monday
    ) async {
        guard isEnabled else {
            status = .disabled
            return
        }
        guard !isRefreshing, !AccountSwitchActivity.isSwitching,
              pendingAccountRefresh != AccountSwitchActivity.generation else { return }

        isRefreshing = true
        status = .refreshing
        let generation = enabledGeneration
        let fetchTask = Task {
            try await fetcher(now, calendar, weekStart)
        }
        let refreshID = UUID()
        inFlightFetchTask = fetchTask
        inFlightRefreshID = refreshID
        defer {
            if inFlightRefreshID == refreshID {
                inFlightFetchTask = nil
                inFlightRefreshID = nil
                isRefreshing = false
            }
        }

        do {
            let refreshedSnapshot = try await withTaskCancellationHandler {
                try await fetchTask.value
            } onCancel: {
                fetchTask.cancel()
            }
            guard isEnabled, generation == enabledGeneration else { return }
            snapshot = refreshedSnapshot
            status = .ready
        } catch is CancellationError {
            guard isEnabled, generation == enabledGeneration else { return }
            status = snapshot == nil ? .idle : .ready
        } catch let error as ProfileUsageError {
            guard isEnabled, generation == enabledGeneration else { return }
            switch error {
            case .credentialsUnavailable, .unsafeCredentialFile, .invalidCredentials:
                snapshot = nil
                status = .credentialsUnavailable
            default:
                status = .unavailable
            }
        } catch {
            guard isEnabled, generation == enabledGeneration else { return }
            status = .unavailable
        }
    }
}
