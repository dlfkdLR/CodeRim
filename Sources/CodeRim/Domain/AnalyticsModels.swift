import CodeRimUsageCore
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

enum AnalyticsRange: String, CaseIterable, Identifiable, Hashable, Sendable {
    case today
    case sevenDays
    case thirtyDays
    case allTime

    var id: Self { self }

    var title: String {
        switch self {
        case .today: "Today"
        case .sevenDays: "7D"
        case .thirtyDays: "30D"
        case .allTime: "All"
        }
    }

    func interval(through end: Date, calendar: Calendar, oldestEvent: Date? = nil) -> DateInterval {
        #if CODERIM_RUST_ACCOUNTING
        return schedule(through: end, calendar: calendar, oldestEvent: oldestEvent, includesBuckets: false).interval
        #else
        let today = calendar.startOfDay(for: end)
        let oldest = oldestEvent ?? end
        let monthStart = calendar.dateInterval(of: .month, for: oldest)?.start ?? today
        let months = calendar.dateComponents([.month], from: monthStart, to: end).month ?? 0
        let allTimeStart = calendar.dateInterval(of: months > 120 ? .year : .month,
                                                 for: monthStart)?.start ?? today
        let start = switch self {
        case .today:
            today
        case .sevenDays:
            calendar.date(byAdding: .day, value: -6, to: today) ?? today
        case .thirtyDays:
            calendar.date(byAdding: .day, value: -29, to: today) ?? today
        case .allTime:
            allTimeStart
        }
        return DateInterval(start: start, end: end)
        #endif
    }

    func bucketIntervals(through end: Date, calendar: Calendar, oldestEvent: Date? = nil) -> [DateInterval] {
        #if CODERIM_RUST_ACCOUNTING
        return schedule(through: end, calendar: calendar, oldestEvent: oldestEvent).buckets
        #else
        let range = interval(through: end, calendar: calendar, oldestEvent: oldestEvent)
        let component: Calendar.Component = switch self {
        case .today: .hour
        case .sevenDays, .thirtyDays: .day
        case .allTime: (calendar.dateComponents([.month], from: range.start, to: end).month ?? 0) > 120 ? .year : .month
        }
        var buckets: [DateInterval] = []
        var cursor = range.start
        while cursor <= end {
            let next = calendar.date(byAdding: component, value: 1, to: cursor)
                ?? cursor.addingTimeInterval(component == .hour ? 3_600 : component == .day ? 86_400 : 2_678_400)
            buckets.append(DateInterval(start: cursor, end: min(next, end.addingTimeInterval(0.000_001))))
            guard next > cursor, next <= end else { break }
            cursor = next
        }
        return buckets
        #endif
    }

    #if CODERIM_RUST_ACCOUNTING
    private struct BucketContext {
        let calendar: Calendar
        var buckets: [DateInterval] = []
    }

    func schedule(through end: Date, calendar: Calendar, oldestEvent: Date? = nil,
                  includesBuckets: Bool = true) -> (interval: DateInterval, buckets: [DateInterval]) {
        let kind: UInt8 = switch self {
        case .today: 0
        case .sevenDays: 1
        case .thirtyDays: 2
        case .allTime: 3
        }
        var state = BucketContext(calendar: calendar)
        let append: cr_calendar_bucket = { raw, start, end in
            guard let raw else { return }
            raw.assumingMemoryBound(to: BucketContext.self).pointee.buckets.append(
                DateInterval(start: Date(timeIntervalSinceReferenceDate: start), end: Date(timeIntervalSinceReferenceDate: end)))
        }
        let start = withUnsafeMutablePointer(to: &state) { context in
            cr_analytics_calendar(kind, end.timeIntervalSinceReferenceDate,
                (oldestEvent ?? end).timeIntervalSinceReferenceDate, context, { raw, operation, from, value, output in
                    guard let raw, let output else { return false }
                    let calendar = raw.assumingMemoryBound(to: BucketContext.self).pointee.calendar
                    let date = Date(timeIntervalSinceReferenceDate: from)
                    let result: Date?
                    switch operation {
                    case CR_START_DAY: result = calendar.startOfDay(for: date)
                    case CR_START_MONTH: result = calendar.dateInterval(of: .month, for: date)?.start
                    case CR_START_YEAR: result = calendar.dateInterval(of: .year, for: date)?.start
                    case CR_MONTH_COUNT:
                        output.pointee = Double(calendar.dateComponents([.month], from: date,
                            to: Date(timeIntervalSinceReferenceDate: value)).month ?? 0)
                        return true
                    case CR_ADD_HOUR: result = calendar.date(byAdding: .hour, value: Int(value), to: date)
                    case CR_ADD_DAY: result = calendar.date(byAdding: .day, value: Int(value), to: date)
                    case CR_ADD_MONTH: result = calendar.date(byAdding: .month, value: Int(value), to: date)
                    case CR_ADD_YEAR: result = calendar.date(byAdding: .year, value: Int(value), to: date)
                    default: return false
                    }
                    guard let result else { return false }
                    output.pointee = result.timeIntervalSinceReferenceDate
                    return true
                }, includesBuckets ? append : nil)
        }
        return (DateInterval(start: Date(timeIntervalSinceReferenceDate: start), end: end), state.buckets)
    }
    #endif
}

struct ModelUsageSummary: Equatable, Sendable, Identifiable {
    let modelID: String?
    let usage: TokenUsage
    let highContextUsage: TokenUsage
    let hasUnknownPricingContext: Bool

    init(
        modelID: String?,
        usage: TokenUsage,
        highContextUsage: TokenUsage = .zero,
        hasUnknownPricingContext: Bool = false
    ) {
        self.modelID = modelID
        self.usage = usage
        self.highContextUsage = highContextUsage
        self.hasUnknownPricingContext = hasUnknownPricingContext
    }

    var id: String { modelID ?? "unknown-model" }
    var displayName: String { modelID ?? "Unknown Model" }

    /// Ordering for the analytics lists.
    ///
    /// Every one of these rows is built by mapping a `Dictionary`, whose order is
    /// arbitrary and reseeded per process, and `sorted(by:)` is not stable — so a
    /// comparator that only looks at the token total leaves rows that *tie* in
    /// whatever order the sort happened to land them. Two projects with the same
    /// total would swap places between refreshes, and again after a relaunch, for
    /// no reason the user can see.
    ///
    /// Each comparator therefore ends in a total order: a tiebreaker on identity,
    /// which never ties, so the same data always produces the same list.
    static func byUsageThenName(_ lhs: Self, _ rhs: Self) -> Bool {
        guard lhs.usage.totalTokens == rhs.usage.totalTokens else {
            return lhs.usage.totalTokens > rhs.usage.totalTokens
        }
        return lhs.id < rhs.id
    }
}

struct UsageBucket: Equatable, Sendable, Identifiable {
    let start: Date
    let end: Date
    let models: [ModelUsageSummary]

    var id: Date { start }
    var usage: TokenUsage {
        models.reduce(TokenUsage.zero) { $0.adding($1.usage) }
    }
}

struct ProjectUsageSummary: Equatable, Sendable, Identifiable {
    let id: String
    let name: String
    let usage: TokenUsage
    let models: [ModelUsageSummary]
    let sessionCount: Int

    /// See `ModelUsageSummary.byUsageThenName`. Name first so a tie reads
    /// alphabetically rather than by an opaque identifier, then the id, which
    /// is unique and settles two projects that share a name.
    static func byUsageThenName(_ lhs: Self, _ rhs: Self) -> Bool {
        guard lhs.usage.totalTokens == rhs.usage.totalTokens else {
            return lhs.usage.totalTokens > rhs.usage.totalTokens
        }
        guard lhs.name == rhs.name else { return lhs.name < rhs.name }
        return lhs.id < rhs.id
    }
}

struct SessionUsageSummary: Equatable, Sendable, Identifiable {
    let id: String
    let projectID: String?
    let projectName: String?
    let startedAt: Date?
    let lastActivityAt: Date
    let usage: TokenUsage
    let models: [ModelUsageSummary]
    let directSubagentCount: Int
    let imageAttachmentCount: Int
    let parentSessionID: String?

    var displayName: String {
        if let projectName, !projectName.isEmpty { return projectName }
        return "Session \(id.prefix(8))"
    }

    /// See `ModelUsageSummary.byUsageThenName`. Sessions recorded in the same
    /// second are common — a batch import gives a whole run one timestamp.
    static func byActivityThenID(_ lhs: Self, _ rhs: Self) -> Bool {
        guard lhs.lastActivityAt == rhs.lastActivityAt else {
            return lhs.lastActivityAt > rhs.lastActivityAt
        }
        return lhs.id < rhs.id
    }
}

/// A total from Codex's local thread index when its JSONL transcript is gone.
/// No token-type or model breakdown can be inferred from this value.
struct IndexedChatUsage: Equatable, Sendable, Identifiable {
    let id: String
    let title: String
    let totalTokens: Int64
    let updatedAt: Date?
}

struct AnalyticsSnapshot: Equatable, Sendable {
    let range: AnalyticsRange
    let interval: DateInterval
    let through: Date
    let usage: TokenUsage
    let quality: DataQuality
    let buckets: [UsageBucket]
    let models: [ModelUsageSummary]
    let projects: [ProjectUsageSummary]
    let sessions: [SessionUsageSummary]
    var indexedChats: [IndexedChatUsage] = []

    static func empty(range: AnalyticsRange, through: Date, calendar: Calendar) -> AnalyticsSnapshot {
        AnalyticsSnapshot(
            range: range,
            interval: range.interval(through: through, calendar: calendar),
            through: through,
            usage: .zero,
            quality: .unavailable,
            buckets: [],
            models: [],
            projects: [],
            sessions: []
        )
    }
}
