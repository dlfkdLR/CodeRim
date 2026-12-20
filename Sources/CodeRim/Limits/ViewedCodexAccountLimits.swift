import Foundation

/// A read that failed after the probe had already renewed the login. The
/// renewed one is the only copy that still works, so it travels with the error.
struct SavedAccountReadError: Error {
    let underlying: Error
    let rotatedLogin: Data
}

/// Reads one saved account's limits in a private Codex home, so the Limits view
/// can look at an account without making it the signed-in one.
struct SavedAccountLimitReader: Sendable {
    /// `rotatedLogin` is set when the probe renewed the login and the saved copy
    /// must be replaced to stay valid.
    func read(loginData: Data) async throws -> (snapshot: AccountLimitsSnapshot, rotatedLogin: Data?) {
        let home = FileManager.default.temporaryDirectory
            .appendingPathComponent("coderim-limits-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: false,
                                                attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: home) }
        let authFile = home.appendingPathComponent("auth.json")
        guard FileManager.default.createFile(atPath: authFile.path, contents: loginData,
                                             attributes: [.posixPermissions: 0o600]) else {
            throw AccountLimitError.processLaunchFailed
        }
        let provider = AppServerLimitProvider(
            runner: AppServerProcessRunner(workingDirectory: home, codexHome: home),
            arguments: ["-c", "cli_auth_credentials_store=\"file\"", "app-server"]
        )
        let snapshot: AccountLimitsSnapshot
        do {
            snapshot = try await provider.readLimits()
        } catch {
            if let after = try? Data(contentsOf: authFile), after != loginData {
                throw SavedAccountReadError(underlying: error, rotatedLogin: after)
            }
            throw error
        }
        let after = try? Data(contentsOf: authFile)
        return (snapshot, after != loginData ? after : nil)
    }
}

/// Which saved Codex account the Limits view shows. `nil` follows the signed-in
/// account (the shared store); choosing another only changes what is displayed.
@MainActor
final class ViewedCodexAccountLimits: ObservableObject {
    @Published private(set) var accountID: String?
    @Published private(set) var snapshot: AccountLimitsSnapshot?
    @Published private(set) var status: AccountLimitStatus = .loading
    @Published private(set) var statusMessage = "Reading account limits…"
    @Published private(set) var isRefreshing = false

    private var generation = 0
    private let reader: (Data) async throws -> (snapshot: AccountLimitsSnapshot, rotatedLogin: Data?)
    /// A login the probe renewed that could not be saved yet, with the saved
    /// copy it replaces. Until it is saved the old copy may no longer work, so
    /// reads use this one, and it is saved at the next chance.
    private var unsaved: [Data: (base: Data, renewed: Data, operation: Int)] = [:]

    init(reader: @escaping (Data) async throws -> (snapshot: AccountLimitsSnapshot, rotatedLogin: Data?)
            = { try await SavedAccountLimitReader().read(loginData: $0) }) {
        self.reader = reader
    }

    /// Saves any renewed login that is still waiting, unless the saved copy has
    /// changed since (the account was signed in again), when the new one wins.
    private func saveWaiting(accounts: CodexAccountStore) {
        for (key, pending) in unsaved {
            let id = String(decoding: key, as: UTF8.self)
            switch accounts.storeRotatedLogin(pending.renewed, for: id, expecting: pending.base) {
            case .saved, .superseded: unsaved[key] = nil
            case .retry: break
            }
        }
    }
    func select(_ id: String?, accounts: CodexAccountStore) async {
        await selectSaved(SavedCodexAccount.sameID(id, accounts.currentID) ? nil : id, accounts: accounts)
    }

    func selectSaved(_ target: String?, accounts: CodexAccountStore) async {
        guard !SavedCodexAccount.sameID(target, accountID) else { return }
        generation += 1
        accountID = target
        snapshot = nil
        status = .loading
        statusMessage = "Reading account limits…"
        isRefreshing = false
        await refresh(accounts: accounts)
    }

    func refresh(accounts: CodexAccountStore) async {
        guard let id = accountID else { return }
        // Requests for the same row can overlap when another refresh is already in flight.
        generation += 1
        let operation = generation
        let key = Data(id.utf8)
        isRefreshing = true
        defer { if generation == operation { isRefreshing = false } }
        var readLogin: Data?
        // A renewed login is kept whichever account is on screen by now:
        // dropping it would leave a saved copy that no longer works.
        @discardableResult
        func keep(_ rotated: Data) -> CodexAccountStore.RotationSaveResult {
            guard let readLogin else { return .superseded }
            // A later request may have renewed this same login while the vault
            // was unavailable. Its pending replacement owns the next retry.
            let base: Data
            if let pending = unsaved[key] {
                guard pending.operation <= operation else { return .superseded }
                base = pending.renewed == readLogin ? pending.base : readLogin
            } else {
                // Another refresh can persist the pending login during this
                // request. Compare against the login the reader actually used.
                base = readLogin
            }
            let outcome = accounts.storeRotatedLogin(rotated, for: id, expecting: base)
            switch outcome {
            case .saved, .superseded:
                if unsaved[key]?.base == base { unsaved[key] = nil }
            case .retry:
                unsaved[key] = (base, rotated, operation)
            }
            return outcome
        }
        do {
            saveWaiting(accounts: accounts)
            guard let saved = try accounts.savedAccount(id) else { throw AccountSwitchError.invalidLogin }
            if unsaved[key]?.base != saved.loginData { unsaved[key] = nil }
            let input = unsaved[key]?.renewed ?? saved.loginData
            readLogin = input
            let result = try await reader(input)
            let rotation = result.rotatedLogin.map(keep)
            guard generation == operation else { return }
            let current: Bool
            switch rotation {
            case .saved: current = true
            case .superseded: current = false
            case .retry, nil: current = try accounts.stillSaved(saved)
            }
            guard current else {
                snapshot = nil
                throw AccountSwitchError.changedLogin
            }
            snapshot = result.snapshot
            status = .ready
            statusMessage = LimitFreshness.text(fetchedAt: result.snapshot.fetchedAt, now: Date())
        } catch {
            if let failed = error as? SavedAccountReadError { keep(failed.rotatedLogin) }
            guard generation == operation else { return }
            status = snapshot == nil ? .unavailable : .stale
            statusMessage = snapshot == nil ? "Account limits unavailable" : "Showing last known limits"
        }
    }
}
