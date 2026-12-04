import CodeRimUsageCore
import Foundation

enum UsageHistoryScope: String, Hashable, Sendable {
    case local
    case account

    var title: String { self == .local ? "This Mac" : "ChatGPT account" }
}

enum UsageDisplayPolicy {
    static func displayedTotal(
        for period: UsagePeriod,
        scope: UsageHistoryScope,
        localSnapshot: UsageSnapshot,
        profileSnapshot: ProfileUsageSnapshot?
    ) -> Int64? {
        if scope == .local { return localSnapshot.totals(for: period).totalTokens }
        // Local logs have no account identity. Neither a date cutoff nor a
        // larger local total can make them safe to add to account-wide usage.
        guard let profileSnapshot else { return nil }
        return switch period {
        // The profile's today bucket belongs to statsAsOf, which can be an old day.
        case .today: nil
        case .week: profileSnapshot.week
        case .month: profileSnapshot.month
        case .allTime: profileSnapshot.lifetime
        }
    }

    static func historyContext(scope: UsageHistoryScope, profileSnapshot: ProfileUsageSnapshot?) -> String {
        guard scope == .account else { return "This Mac" }
        guard let profileSnapshot else { return "Unavailable" }
        return "Through \(profileSnapshot.statsAsOf.formatted(.dateTime.month(.abbreviated).day()))"
    }

    static let accountHistoryHelp = "ChatGPT's account total already includes synced local and cloud usage. "
        + "Local totals are not added again. Recent usage appears after the server updates its totals. "
        + "This Mac's live usage and account-unassigned history remain available separately."

    static let localHistoryHelp = "Local session usage on this Mac across accounts. "
        + "Switching accounts does not reset or reassign this history."
}

/// The store performs invalidation and scheduling on its existing main-actor lifecycle.
struct ProfileSyncDecision {
    let enabled: Bool
    let invalidateSnapshot: Bool
    let scheduleRefresh: Bool

    init(allowed: Bool, requested: @autoclosure () -> Bool, wasEnabled: Bool = false,
         weekStartChanged: Bool = false) {
        // Live-only stores never read the saved profile-sync preference.
        enabled = allowed && requested()
        invalidateSnapshot = enabled && weekStartChanged
        scheduleRefresh = enabled && (!wasEnabled || weekStartChanged)
    }
}
