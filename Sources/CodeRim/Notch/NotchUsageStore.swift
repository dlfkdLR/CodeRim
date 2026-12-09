import AppKit
import Combine
import os

/// Fetches every provider on a timer and keeps the last good answer around, so
/// a dropped network shows yesterday's number dimmed rather than a blank ring.
@MainActor
final class NotchUsageStore: ObservableObject {
    @Published private(set) var snapshots: [ProviderSnapshot] = []
    /// Providers with a fetch in flight, so the cell can show it happening.
    @Published private(set) var refreshing: Set<String> = []
    /// Providers whose last fetch was refused by macOS, cleared as soon as one
    /// succeeds. The settings row's only honest basis for offering to ask again.
    @Published private(set) var refusedAccess: Set<String> = []

    private let providers: [any NotchProvider]
    /// A response belongs to the connection that started it. Checking only
    /// `disconnected` would accept an old response after a quick off/on toggle.
    private var connectionVersions: [String: UUID] = [:]
    /// Providers the user has switched off. They are not fetched at all — their
    /// credential is never read, which is the whole point of switching one off.
    /// Filtering the results afterwards would still touch the keychain.
    @Published var disconnected: Set<String> = [] {
        didSet {
            guard disconnected != oldValue else { return }
            for id in disconnected.symmetricDifference(oldValue) {
                connectionVersions[id] = UUID()
            }
            snapshots.removeAll { disconnected.contains($0.id) }
            refusedAccess.subtract(disconnected)
            // Prune lastGood too: every archive save includes it, and a disabled provider must not return on
            // launch.
            for id in disconnected { lastGood.removeValue(forKey: id) }
            saveArchive()
            refreshNow()
        }
    }

    /// Share one provider order between notch snapshots and Settings summaries.
    @Published var order: [String] = [] {
        didSet {
            let preference = order
            guard preference != oldValue else { return }
            // Reordered in place, not refetched. The user has just dragged a
            // row and the rings have to follow now; re-reading every credential
            // to answer a question about layout would spend Claude's
            // rate-limit budget on nothing.
            snapshots = ProviderOrder.arrange(snapshots, by: registration(for: preference).keys, id: \.id)
        }
    }

    private struct Registration {
        let source: [String]
        let preference: [String]
        let positions: [Int]
        let keys: [String]
        private let ranks: [String: UInt16]

        init(source: [String], preference: [String]) {
            self.source = source
            self.preference = preference
            positions = ProviderOrder.arrange(Array(source.indices), by: preference) { source[$0] }
            keys = positions.map { source[$0] }
            var indexed: [String: UInt16] = [:]
            if keys.count <= 4096 {
                indexed.reserveCapacity(keys.count)
                for (i, key) in keys.enumerated() {
                    if indexed.updateValue(UInt16(i), forKey: key) != nil {
                        indexed.removeAll()
                        break
                    }
                }
            }
            self.ranks = indexed
        }

        /// A single fetch replaces, inserts or removes one known provider. Restored
        /// snapshots with duplicate, unexpected or unsorted IDs use the full ordering rule.
        func updating(_ items: [ProviderSnapshot], with fresh: ProviderSnapshot?, for key: String) -> [ProviderSnapshot]? {
            guard let rank = ranks[key], items.count <= 4096 else { return nil }
            if let fresh, fresh.id != key { return nil }
            // Validate the published order while finding the row. A later duplicate
            // or unknown ID still requires a full reconciliation.
            var previous: UInt16?
            var slot = 0
            for index in items.indices {
                guard let current = ranks[items[index].id] else { return nil }
                if let previous, current <= previous { return nil }
                previous = current
                if current < rank { slot += 1 }
            }
            var updated = items
            if slot < items.count, items[slot].id == key {
                if let fresh { updated[slot] = fresh } else { updated.remove(at: slot) }
            } else if let fresh {
                updated.insert(fresh, at: slot)
            }
            return updated
        }
    }

    private var registrationCache: Registration?

    private func registration(for preference: [String]) -> Registration {
        if let cached = registrationCache, cached.preference == preference,
           providers.indices.allSatisfy({ providers[$0].id == cached.source[$0] }) {
            return cached
        }
        let resolved = Registration(source: providers.map(\.id), preference: preference)
        registrationCache = resolved
        return resolved
    }

    /// `providers` in the user's order. Every read of `providers` that ends up
    /// on screen goes through this.
    private var orderedProviders: [any NotchProvider] {
        let preference = order
        guard !preference.isEmpty else { return providers }
        return registration(for: preference).positions.map { providers[$0] }
    }

    /// Whether any provider is actively being used right now. Your usage cannot
    /// move while nothing is running, so polling hard through a quiet afternoon
    /// spends rate-limit budget to re-read a number that has not changed.
    var isBusy: () -> Bool = { false }

    private let refreshInterval: TimeInterval
    /// Allow multiple failed idle refreshes before dimming; this must exceed idleRefreshInterval.
    private let staleAfter: TimeInterval
    /// How often to look when nothing is running.
    private let idleRefreshInterval: TimeInterval
    private var lastAttempt: Date?

    private let archive: UsageArchive
    #if CODERIM_RUST_ACCOUNTING
    private let archiveWriter = UsageArchive.Writer()
    #endif
    private var lastGood: [String: (snapshot: ProviderSnapshot, fetchedAt: Date)] = [:]
    /// The account each remembered reading was taken for (`NotchProvider.accountIdentity()`).
    private var lastGoodOwners: [String: String] = [:]
    private var localTokenReadings: [String: LocalTokenUsage] = [:]
    private var localTokenSubscriptions: [String: AnyCancellable] = [:]
    private var timer: Timer?
    private var refreshTask: Task<Void, Never>?
    /// Set synchronously before the task exists, so "is one already running"
    /// never depends on when the task body happens to start.
    private var isRefreshing = false
    private var queuedRefreshes: Set<String> = []
    private var refreshWaiters: [String: CheckedContinuation<Void, Never>] = [:]
    private var wakeObserver: NSObjectProtocol?
    private var appLaunchObserver: NSObjectProtocol?
    private var appTerminateObserver: NSObjectProtocol?

    init(
        providers: [any NotchProvider],
        refreshInterval: TimeInterval = 60,
        idleRefreshInterval: TimeInterval = 5 * 60,
        staleAfter: TimeInterval = 15 * 60,
        archive: UsageArchive = UsageArchive(),
        startupArchive: UsageArchive.Restore? = nil,
        disconnected: Set<String> = [],
        order: [String] = []
    ) {
        self.providers = providers
        self.refreshInterval = refreshInterval
        self.idleRefreshInterval = idleRefreshInterval
        self.staleAfter = staleAfter
        self.archive = archive

        // Initialize the Published wrapper directly: didSet would save the still-empty lastGood and erase
        // the archive.
        _disconnected = Published(initialValue: disconnected)
        // Through the wrapper's storage for the same reason `_disconnected` is:
        // a plain assignment runs the `didSet`, which sorts a `snapshots` that
        // does not exist yet and is then immediately thrown away below.
        _order = Published(initialValue: order)
        lastGood = archive.restore(reusing: startupArchive).readings
        lastGoodOwners = lastGood.compactMapValues { $0.snapshot.accountIdentity }
        // A reading taken for another account — one signed out while CodeRim was not running, or
        // one archived before readings recorded their account — is not restored, not even dimmed.
        var restoredForeignAccount = false
        for provider in providers where !disconnected.contains(provider.id) && lastGood[provider.id] != nil {
            if !provider.acceptsArchived(owner: lastGoodOwners[provider.id]) {
                lastGood.removeValue(forKey: provider.id)
                lastGoodOwners.removeValue(forKey: provider.id)
                restoredForeignAccount = true
            }
        }
        if restoredForeignAccount { saveArchive() }
        // Prune on launch too: a no-op preference binding may never run the disconnected didSet.
        if lastGood.keys.contains(where: disconnected.contains) {
            for id in disconnected { lastGood.removeValue(forKey: id) }
            saveArchive()
        }
        // Filtered here, not only in `didSet`. The store is built before the
        // preference reaches it, so an unfiltered first pass draws every
        // switched-off provider for as long as it takes the binding to arrive.
        snapshots = orderedProviders.filter { !disconnected.contains($0.id) }.compactMap { provider in
            if !provider.isVisibleWhenAbsent && provider.account() == nil {
                return nil
            }
            guard let remembered = lastGood[provider.id] else { return Self.placeholder(provider) }
            var snapshot = remembered.snapshot
            snapshot.status = .stale(since: remembered.fetchedAt)
            return snapshot
        }
    }

    /// Enough to list the providers in settings without exposing them.
    var providerSummaries: [ProviderSummary] {
        orderedProviders.map { provider in
            ProviderSummary(id: provider.id, name: provider.displayName,
                            glyph: provider.glyph,
                            account: disconnected.contains(provider.id) ? nil : provider.account(),
                            signIn: provider.signInRoute,
                            wasRefusedAccess: refusedAccess.contains(provider.id))
        }
    }

    /// An account boundary must discard both current and archived account readings.
    /// Connection versions also reject a result already in flight for the old account.
    func invalidateAccount(providerID: String) {
        connectionVersions[providerID] = UUID()
        lastGood.removeValue(forKey: providerID)
        saveArchive(changed: providerID)
        refusedAccess.remove(providerID)
        if let provider = providers.first(where: { $0.id == providerID }),
           let index = snapshots.firstIndex(where: { $0.id == providerID }) {
            var placeholder = Self.placeholder(provider)
            // This Mac spans accounts; only the account quota is invalidated.
            if let reading = localTokenReadings[providerID] {
                placeholder.localTokenUsage = reading
                placeholder.todaysTokens = reading.total
            }
            snapshots[index] = placeholder
        }
    }

    func lastUpdatedAt(providerID: String) -> Date? {
        lastGood[providerID]?.fetchedAt
    }

    func start() {
        guard timer == nil else { return }
        refreshNow()

        let timer = Timer(timeInterval: refreshInterval, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer

        // Waking up is the one moment the numbers are guaranteed to be wrong.
        wakeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshNow() }
        }

        // Detect apps launching or quitting (e.g. Ollama) so dynamic providers update immediately.
        appLaunchObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didLaunchApplicationNotification, object: nil, queue: .main
        ) { [weak self] notif in
            guard let app = notif.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication else { return }
            if app.bundleIdentifier == "com.electron.ollama" || app.localizedName?.localizedCaseInsensitiveContains("ollama") == true {
                MainActor.assumeIsolated { self?.refreshNow() }
            }
        }

        appTerminateObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didTerminateApplicationNotification, object: nil, queue: .main
        ) { [weak self] notif in
            guard let app = notif.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication else { return }
            if app.bundleIdentifier == "com.electron.ollama" || app.localizedName?.localizedCaseInsensitiveContains("ollama") == true {
                MainActor.assumeIsolated { self?.refreshNow() }
            }
        }
    }

    func stop() {
        timer?.invalidate()
        timer = nil
        refreshTask?.cancel()
        isRefreshing = false
        // Block-based observers are not removed by `removeObserver(self)`.
        if let wakeObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(wakeObserver)
            self.wakeObserver = nil
        }
        if let appLaunchObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(appLaunchObserver)
            self.appLaunchObserver = nil
        }
        if let appTerminateObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(appTerminateObserver)
            self.appTerminateObserver = nil
        }
    }

    /// Decides whether this tick is worth a request at all.
    private func tick() {
        let waited = lastAttempt.map { Date().timeIntervalSince($0) } ?? .greatestFiniteMagnitude
        guard Self.shouldRefresh(
            isBusy: isBusy(),
            sinceLastAttempt: waited,
            idleInterval: idleRefreshInterval
        ) else { return }
        refreshNow()
    }

    /// Poll at full rate while something is running; otherwise wait out the
    /// idle interval. Pure, so the schedule can be tested without a clock.
    static func shouldRefresh(
        isBusy: Bool,
        sinceLastAttempt: TimeInterval,
        idleInterval: TimeInterval
    ) -> Bool {
        isBusy || sinceLastAttempt >= idleInterval
    }

    func refreshNow() {
        guard !isRefreshing else {
            NotchLog.usage.notice("refresh skipped: one already in flight")
            return
        }
        isRefreshing = true
        lastAttempt = Date()
        refreshTask = Task { [weak self] in
            await self?.refresh()
            self?.isRefreshing = false
        }
    }

    func refresh() async {
        let live = orderedProviders.filter { !disconnected.contains($0.id) }
        let versions = connectionVersions
        // Providers are read side by side: one slow or hanging endpoint must not hold back the rest,
        // and a full pass takes as long as the slowest read rather than the sum of all of them.
        // Each provider still has at most one read in flight (`refreshing`).
        var reads: [Task<Void, Never>] = []
        for provider in live {
            // A targeted refresh may already own this provider. Preserve its result.
            guard !refreshing.contains(provider.id), isCurrent(provider.id, version: versions[provider.id]) else { continue }
            refreshing.insert(provider.id)
            // Inherits the main actor; the reads interleave at their network waits.
            reads.append(Task { [weak self] in
                guard let self else { return }
                let fresh = await self.snapshot(from: provider, version: versions[provider.id])
                if self.isCurrent(provider.id, version: versions[provider.id]) {
                    self.apply(fresh, providerID: provider.id)
                }
                self.finishRefresh(provider.id)
            })
        }
        let started = reads
        await withTaskCancellationHandler {
            for read in started { await read.value }
        } onCancel: {
            for read in started { read.cancel() }
        }
    }

    /// Quota fetches can be stale, slow, or offline while transcripts keep growing.
    /// Publish local totals directly, including the initial load and midnight rollover.
    func bindLocalUsage(_ usage: UsageStore, providerID: String) {
        guard usage.provider.rawValue == providerID else { return }
        updateLocalUsage(LocalTokenUsage(snapshot: usage.snapshot, hasLoaded: usage.hasLoadedSnapshot),
                         providerID: providerID)
        localTokenSubscriptions[providerID] = usage.$snapshot
            .combineLatest(usage.$hasLoadedSnapshot)
            .map { LocalTokenUsage(snapshot: $0.0, hasLoaded: $0.1) }
            .removeDuplicates()
            .receive(on: RunLoop.main)
            .sink { [weak self] reading in
                self?.updateLocalUsage(reading, providerID: providerID)
            }
    }

    private func updateLocalUsage(_ reading: LocalTokenUsage, providerID: String) {
        localTokenReadings[providerID] = reading
        guard let index = snapshots.firstIndex(where: { $0.id == providerID }),
              snapshots[index].localTokenUsage != reading else { return }
        var updated = snapshots[index]
        updated.localTokenUsage = reading
        updated.todaysTokens = reading.total
        snapshots[index] = updated
    }

    private func apply(_ fresh: ProviderSnapshot?, providerID: String) {
        var fresh = fresh
        if let reading = localTokenReadings[providerID] {
            fresh?.localTokenUsage = reading
            fresh?.todaysTokens = reading.total
        }
        let current = snapshots
        // Removing the only visible row leaves at most one result to publish.
        if current.isEmpty || (current.count == 1 && current[0].id == providerID) {
            snapshots = fresh.map { [$0] } ?? []
            return
        }
        let registered = registration(for: order)
        if let updated = registered.updating(current, with: fresh, for: providerID) {
            snapshots = updated
            return
        }
        let keys = registered.keys
        var updated = current.filter { $0.id != providerID }
        if let fresh { updated.append(fresh) }
        // Include registration order for providers missing from the saved order.
        // Publish once so a refresh never briefly removes or moves a visible ring.
        snapshots = ProviderOrder.arrange(updated, by: keys, id: \.id)
    }

    private func finishRefresh(_ providerID: String) {
        refreshing.remove(providerID)
        refreshWaiters.removeValue(forKey: providerID)?.resume()
    }

    private func queueRefresh(_ providerID: String) {
        guard queuedRefreshes.insert(providerID).inserted else { return }
        // This task inherits the explicit refresh's interaction context, including browser opt-in.
        Task { [weak self] in
            guard let self else { return }
            await withCheckedContinuation { continuation in
                if self.refreshing.contains(providerID) { self.refreshWaiters[providerID] = continuation }
                else { continuation.resume() }
            }
            self.queuedRefreshes.remove(providerID)
            guard !Task.isCancelled else { return }
            self.refresh(providerID: providerID)
        }
    }

    /// Refresh only this provider to preserve the others’ rate-limit budgets.
    func refresh(providerID: String) {
        guard let provider = providers.first(where: { $0.id == providerID }),
              !disconnected.contains(providerID) else { return }
        if refreshing.contains(providerID) {
            queueRefresh(providerID)
            return
        }

        refreshing.insert(providerID)
        let version = connectionVersions[providerID]
        Task { [weak self] in
            guard let self else { return }
            defer { self.finishRefresh(providerID) }
            let fresh = await self.snapshot(from: provider, version: version)
            if self.isCurrent(providerID, version: version) {
                self.apply(fresh, providerID: providerID)
            }
            self.lastAttempt = Date()
            // A beat of visible work even when the answer was instant: a spinner
            // that flashes for one frame reads as a glitch, not as a refresh.
            try? await Task.sleep(nanoseconds: 380_000_000)
        }
    }

    /// Discard local readings and stop fetching. Borrowed vendor credentials remain untouched; app-
    /// owned sessions may sign out.
    func signOut(providerID: String) {
        guard let provider = providers.first(where: { $0.id == providerID }) else { return }

        // The settings binding calls signOut before delivering disconnected.
        // Invalidate pending responses immediately, before that binding arrives.
        connectionVersions[providerID] = UUID()
        refusedAccess.remove(providerID)
        snapshots.removeAll { $0.id == providerID }
        lastGood.removeValue(forKey: providerID)
        #if CODERIM_RUST_ACCOUNTING
        archiveWriter.reset()
        #endif
        archive.forget(providerID)

        Task { await provider.signOut() }
    }

    /// Use an owned sign-in modal or the borrowed credential’s app/guidance; return whether a
    /// destination opened.
    @discardableResult
    func signIn(providerID: String) -> Bool {
        guard let provider = providers.first(where: { $0.id == providerID }) else { return false }

        // Already holding a usable credential: connecting is the whole job, and
        // throwing up a sign-in window over a signed-in account is just noise.
        if provider.account() != nil {
            refresh(providerID: providerID)
            return true
        }

        return openAccountSource(providerID: providerID)
    }

    /// Reads one provider now and reports whether it produced a reading. Used while a
    /// sign-in is being watched, so adding a provider can finish on its own.
    func connects(providerID: String) async -> Bool {
        guard let provider = providers.first(where: { $0.id == providerID }) else { return false }
        provider.forgetCachedCredential()
        refresh(providerID: providerID)
        // The refresh runs in its own task; wait for it (a queued one included) to settle.
        for _ in 0..<300 {
            try? await Task.sleep(for: .milliseconds(100))
            if !refreshing.contains(providerID) { break }
        }
        guard let snapshot = snapshots.first(where: { $0.id == providerID }) else { return false }
        if case .ok = snapshot.status { return snapshot.hasReading || provider.account() != nil }
        return false
    }

    /// Drop the cached credential before retrying so a previously declined Keychain prompt can
    /// reappear.
    func reauthorize(providerID: String) {
        providers.first { $0.id == providerID }?.forgetCachedCredential()
        refresh(providerID: providerID)
    }

    /// Open the account-change destination even when signed in; the ordinary sign-in shortcut would
    /// skip it.
    @discardableResult
    func openAccountSource(providerID: String) -> Bool {
        guard let provider = providers.first(where: { $0.id == providerID }) else { return false }

        switch provider.signInRoute {
        case .modal:
            provider.presentSignIn()
            return true
        case .openApp(let bundleID, _):
            guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID)
            else { return false }
            NSWorkspace.shared.openApplication(at: url, configuration: .init())
            return true
        case .guidance:
            // Claude Code: nothing to open. The row's guidance is the whole
            // answer, so the sheet has to show it rather than pretend.
            return false
        case .guided:
            return SignInLauncher.perform(provider.signInRoute)
        }
    }

    private func saveArchive(changed: String? = nil) {
        lastGoodOwners = lastGoodOwners.filter { lastGood[$0.key] != nil }
        #if CODERIM_RUST_ACCOUNTING
        archiveWriter.save(to: archive, readings: lastGood, owners: lastGoodOwners, changed: changed)
        #else
        archive.save(lastGood, owners: lastGoodOwners)
        #endif
    }

    private func isCurrent(_ providerID: String, version: UUID?) -> Bool {
        !Task.isCancelled && !disconnected.contains(providerID)
            && connectionVersions[providerID] == version
    }

    private func snapshot(from provider: NotchProvider, version: UUID?) async -> ProviderSnapshot? {
        // A provider may have been switched off before its read started.
        // Do not read its credential at all.
        guard isCurrent(provider.id, version: version) else { return nil }
        do {
            // An HTTP 200 only says the request worked, not that it was for the account signed in
            // now: another tool can switch accounts while the request is in flight. Compare the
            // account before and after, and read once more for the new account on a mismatch.
            var owner = provider.accountIdentity()
            var fresh = try await provider.fetchSnapshot()
            guard isCurrent(provider.id, version: version) else { return nil }
            var after = provider.accountIdentity()
            if after != owner {
                NotchLog.usage.notice("\(provider.id, privacy: .public): account changed during a read; reading again")
                owner = after
                fresh = try await provider.fetchSnapshot()
                guard isCurrent(provider.id, version: version) else { return nil }
                after = provider.accountIdentity()
                guard after == owner else { return unattributed(provider: provider, answer: fresh) }
            }
            fresh.accountPlan = fresh.accountPlan ?? provider.account()?.plan
            fresh.accountIdentity = owner
            lastGood[provider.id] = (fresh, Date())
            lastGoodOwners[provider.id] = owner
            saveArchive(changed: provider.id)
            refusedAccess.remove(provider.id)
            NotchLog.usage.debug("\(provider.id, privacy: .public): \(fresh.windows.count) window(s)")
            return fresh
        } catch {
            guard isCurrent(provider.id, version: version) else { return nil }
            NotchLog.usage.error("\(provider.id, privacy: .public) failed: \(String(describing: error), privacy: .private)")
            return degraded(provider: provider, error: error)
        }
    }

    /// The read again after an account change still could not say whose answer it is: the account kept
    /// changing, or the second read failed and its reader forgot the account. Nothing remembered belongs
    /// to the account now signed in, so it is dropped; the cell stays, with the second read's failure or a
    /// note that the account changed, and the next refresh reads again.
    private func unattributed(provider: NotchProvider, answer: ProviderSnapshot) -> ProviderSnapshot? {
        lastGood[provider.id] = nil
        saveArchive(changed: provider.id)
        guard provider.isVisibleWhenAbsent else { return nil }
        var empty = Self.placeholder(provider)
        empty.status = answer.status == .ok || answer.status.isStale
            ? .error("The account changed while CodeRim was reading it. It reads again shortly.")
            : answer.status
        return empty
    }

    /// A failed fetch never invents a number: it either re-shows the last good
    /// one marked stale, or shows the cell with no reading at all.
    private func degraded(provider: NotchProvider, error: Error) -> ProviderSnapshot? {
        if !provider.isVisibleWhenAbsent {
            lastGood[provider.id] = nil
            saveArchive(changed: provider.id)
            return nil
        }

        let status = Self.status(for: error)

        // Keep access denial separately from retained reading quality so Settings can offer the Keychain
        // retry action.
        if case .accessDenied = status {
            refusedAccess.insert(provider.id)
        } else {
            refusedAccess.remove(provider.id)
        }

        // Account/endpoint changes invalidate prior readings; do not present old-account values as merely
        // stale.
        if Self.supersedesHistory(status) {
            lastGood[provider.id] = nil
            saveArchive(changed: provider.id)
            var empty = Self.placeholder(provider)
            empty.status = status
            return empty
        }

        // A reading kept for an account that is no longer signed in is not re-shown for the new one.
        if (lastGoodOwners[provider.id] != nil || provider.requiresVerifiedArchiveOwner),
           !provider.acceptsArchived(owner: lastGoodOwners[provider.id]) {
            lastGood[provider.id] = nil
            saveArchive(changed: provider.id)
        }
        guard let previous = lastGood[provider.id] else {
            var empty = Self.placeholder(provider)
            empty.status = status
            return empty
        }

        // A stale-but-recent reading is still worth showing undimmed; past the
        // window it gets marked, and the ring dims.
        let age = Date().timeIntervalSince(previous.fetchedAt)
        var snapshot = previous.snapshot
        snapshot.status = age > staleAfter ? .stale(since: previous.fetchedAt) : previous.snapshot.status
        return snapshot
    }

    /// True when the new status makes any remembered reading untrue rather than
    /// merely old.
    static func supersedesHistory(_ status: ProviderStatus) -> Bool {
        switch status {
        case .needsAuth, .unsupported: return true
        // A refusal says nothing about the reading — the credential is there
        // and still valid, we were simply not let in to re-read it. Discarding
        // the last number would punish someone for pressing the wrong button.
        case .accessDenied:            return false
        case .ok, .stale, .error:      return false
        }
    }

    /// Exposed for the tests: the store never invents a reading, so what a
    /// failure looks like is worth pinning down.
    static func statusForTesting(_ error: Error) -> ProviderStatus { status(for: error) }

    /// Exposed so a test can hold the shipped defaults to the margin they are
    /// supposed to keep, without re-typing the numbers on both sides.
    var staleAfterForTesting: TimeInterval { staleAfter }
    var idleRefreshIntervalForTesting: TimeInterval { idleRefreshInterval }

    private static func status(for error: Error) -> ProviderStatus {
        switch error {
        case NotchProviderError.needsAuth:
            return .needsAuth
        case NotchProviderError.credentialExpired:
            // Ages the reading rather than discarding it: the number was true
            // when it was taken, and the token will refresh itself in the
            // ordinary course of using the app that owns it.
            return .stale(since: Date())
        case NotchProviderError.rateLimited:
            // Not an error the user can do anything about, and the last good
            // reading is still roughly true, so it reads as staleness.
            return .stale(since: Date())
        case NotchProviderError.accessDenied:
            return .accessDenied
        case NotchProviderError.nothingMetered(let why):
            return .unsupported(why)
        case NotchProviderError.badResponse(let code):
            return .error("HTTP \(code)")
        case NotchProviderError.responseTooLarge:
            return .error("Response too large")
        default:
            return .error((error as NSError).localizedDescription)
        }
    }

    private static func placeholder(_ provider: NotchProvider) -> ProviderSnapshot {
        ProviderSnapshot(
            id: provider.id,
            displayName: provider.displayName,
            glyph: provider.glyph,
            fidelity: .official,
            status: .stale(since: .distantPast),
            windows: []
        )
    }
}
